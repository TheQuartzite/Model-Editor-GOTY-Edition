//! Turns the files of an old mod into TPF3's: models, meshes, materials, animations.
//!
//! What changes between the games was worked out from TPF3's modding wiki and from two
//! projects that documented it: tpf2-to-tpf3-agent-kit (github.com/3rdJCG) and
//! TpF2-TpF3-Vehicle-Converter (github.com/kozutti), both MIT.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

use super::cargo;
use super::look::{group_of, key, stem, Game, OldMod, SoundPlan, Vehicle, MODELS};
use super::pictures::{self, Clear, Role};
use super::sounds;
use super::value::V;
use super::{Fix, Options, Report};
use crate::material::{self, Catalog};
use crate::msh::RawMesh;

const IDENTITY: [f64; 16] = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];
const ROOT: &str = "RootNode";
const NO_ALBEDO: &str = "::/placeholders/mat/tex/unknown_albedo_1k.dds";
const NO_SURFACE: &str = "::/placeholders/mat/tex/default_metal_gloss_ao.dds";
const NO_NORMAL: &str = "::/assets/shared/mat/tex/default_normal_map.dds";
/// Lamp materials of the old games that TPF3 has under the same name.
const GAME_MATERIALS: &[&str] = &[
    "vehicle/train/emissive/train_all_lights.mtl",
    "vehicle/train/emissive/train_red_lights.mtl",
];

/// A slow piece of work whose result has a name already.
pub struct Job {
    /// Below the vehicle folder.
    pub to: String,
    pub from: String,
    pub what: Work,
}

pub enum Work {
    Picture { role: Role, flip_gloss: bool },
    Copy,
    Sound,
}

/// A mesh that has been converted.
#[derive(Clone)]
struct Mesh {
    name: String,
    parts: usize,
    tangents: bool,
    /// What the `.msh` said: TPF1 kept materials and animations there.
    data: V,
    lo: [f64; 3],
    hi: [f64; 3],
}

/// The nodes of one level of detail, numbered as the old games did.
#[derive(Default)]
struct Level {
    names: Vec<String>,
    /// The mesh or group file of each node, as a key.
    files: Vec<String>,
}

pub struct Porter<'a> {
    pub m: &'a OldMod,
    pub opt: &'a Options,
    pub report: Report,
    /// Files below the vehicle folder.
    pub files: Vec<(String, Vec<u8>)>,
    pub jobs: Vec<Job>,
    /// The old files that were used.
    pub used: BTreeSet<String>,
    pub texts: BTreeSet<String>,
    /// The new name of each ported vehicle, by key.
    pub names: BTreeMap<String, String>,
    folder: String,
    catalog: Catalog,
    taken: BTreeSet<String>,
    same: HashMap<(String, u64), String>,
    meshes: HashMap<String, Option<Mesh>>,
    materials: HashMap<(String, bool), String>,
    textures: HashMap<(String, Role), Option<String>>,
    clear: HashMap<String, Clear>,
    animations: HashMap<String, Option<(String, f64)>>,
    groups: HashMap<String, Option<V>>,
    loads: HashMap<String, Option<String>>,
    sets: HashMap<String, Option<String>>,
    wavs: HashMap<String, Option<String>>,
}

/// Letters, digits and underscores, in lower case.
pub fn plain(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_');
    if out.is_empty() {
        "x".into()
    } else {
        out.into()
    }
}

/// A node's name: like [`plain`], but the case stays.
fn node_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_');
    if out.is_empty() {
        "node".into()
    } else {
        out.into()
    }
}

/// `body_lod_1_x` → `body_x`: the same part has the same name at every distance.
fn without_level(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let Some(at) = lower.find("lod") else {
        return name.to_string();
    };
    let digits_from = at + 3 + usize::from(lower[at + 3..].starts_with('_'));
    let end = digits_from
        + lower[digits_from..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
    let starts_word = at == 0 || matches!(lower.as_bytes()[at - 1], b'_' | b'-');
    if end == digits_from || !starts_word {
        return name.to_string();
    }
    let joined = format!(
        "{}{}",
        name[..at].trim_end_matches(['_', '-']),
        &name[end..]
    );
    let joined = joined.trim_matches(['_', '-']);
    if joined.is_empty() {
        name.to_string()
    } else {
        joined.to_string()
    }
}

/// A node name that isn't in `taken` yet.
fn unique(taken: &mut BTreeSet<String>, wanted: String) -> String {
    let mut name = wanted.clone();
    let mut n = 2;
    while !taken.insert(name.clone()) {
        name = format!("{wanted}_{n}");
        n += 1;
    }
    name
}

fn empty() -> V {
    V::List(vec![])
}

fn on_the_game(event: &str) -> V {
    V::map([
        ("type", V::s("FILE_REF")),
        (
            "params",
            V::map([("id", V::Str(format!("::/vehicle/shared/ani/{event}.ani")))]),
        ),
    ])
}

/// Every node with a given name.
fn find_node<'a>(n: &'a mut V, name: &str) -> Option<&'a mut V> {
    if n.get("name").and_then(V::text) == Some(name) {
        return Some(n);
    }
    n.get_mut("children")?
        .list_mut()
        .iter_mut()
        .find_map(|c| find_node(c, name))
}

fn any_node(n: &V, f: &dyn Fn(&V) -> bool) -> bool {
    f(n) || n
        .get("children")
        .map(V::list)
        .unwrap_or_default()
        .iter()
        .any(|c| any_node(c, f))
}

impl<'a> Porter<'a> {
    pub fn new(m: &'a OldMod, opt: &'a Options) -> Self {
        Porter {
            m,
            opt,
            folder: format!("vehicle/train/{}", opt.mod_id),
            report: Report::default(),
            files: Vec::new(),
            jobs: Vec::new(),
            used: BTreeSet::new(),
            texts: BTreeSet::new(),
            names: BTreeMap::new(),
            catalog: Catalog::default(),
            taken: BTreeSet::new(),
            same: HashMap::new(),
            meshes: HashMap::new(),
            materials: HashMap::new(),
            textures: HashMap::new(),
            clear: HashMap::new(),
            animations: HashMap::new(),
            groups: HashMap::new(),
            loads: HashMap::new(),
            sets: HashMap::new(),
            wavs: HashMap::new(),
        }
    }

    /// The path below `content/` of the vehicle folder.
    pub fn folder(&self) -> &str {
        &self.folder
    }

    /// Where a file of the new mod is, as any other file of it can write it.
    fn full_path(&self, path: &str) -> String {
        format!("/{}/{path}", self.folder)
    }

    /// A free name in `dir` for the old file `old`: its own, then with the folders it
    /// was in put in front.
    pub fn name(&mut self, dir: &str, old: &str, ending: &str) -> String {
        let parts: Vec<&str> = old.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
        let own = plain(stem(old));
        // Paths in a mod have to stay under 100 characters, and a mesh has a `.blob`.
        let room = 99usize
            .saturating_sub(self.folder.len() + dir.len() + ending.len() + 6)
            .max(12);
        let cut = |s: String| s.chars().take(room).collect::<String>();
        let mut wanted = own.clone();
        for up in parts.iter().rev().skip(1).take(4) {
            if !self
                .taken
                .contains(&format!("{dir}{}{ending}", cut(wanted.clone())))
            {
                break;
            }
            wanted = format!("{}_{wanted}", plain(up));
        }
        let mut path = format!("{dir}{}{ending}", cut(wanted));
        let mut n = 2;
        while !self.taken.insert(path.clone()) {
            let own: String = own.chars().take(room - 4).collect();
            path = format!("{dir}{own}_{n}{ending}");
            n += 1;
        }
        path
    }

    /// The name of an earlier file with the same contents, if they are to be shared.
    fn twin(&mut self, dir: &str, contents: &[&[u8]], what: impl Hash) -> (u64, Option<String>) {
        let mut h = DefaultHasher::new();
        contents.hash(&mut h);
        what.hash(&mut h);
        let h = h.finish();
        let found = self
            .same
            .get(&(dir.to_string(), h))
            .filter(|_| self.opt.merge_same)
            .cloned();
        if found.is_some() {
            self.report.merged += 1;
        }
        (h, found)
    }

    fn put(&mut self, dir: &str, old: &str, ending: &str, contents: Vec<u8>) -> String {
        let (h, twin) = self.twin(dir, &[&contents], "");
        if let Some(t) = twin {
            return t;
        }
        let name = self.name(dir, old, ending);
        self.files.push((name.clone(), contents));
        self.same.insert((dir.to_string(), h), name.clone());
        name
    }

    fn use_file(&mut self, path: &str) -> Option<String> {
        let real = self.m.source.find(path)?.to_string();
        self.used.insert(real.clone());
        Some(real)
    }

    // ----- Meshes -----

    fn mesh(&mut self, file: &str) -> Option<Mesh> {
        let k = key(file);
        if let Some(m) = self.meshes.get(&k) {
            return m.clone();
        }
        let made = self.make_mesh(file);
        self.meshes.insert(k, made.clone());
        made
    }

    fn make_mesh(&mut self, file: &str) -> Option<Mesh> {
        let path = format!("res/models/mesh/{file}");
        let (Some(msh), Some(blob)) =
            (self.use_file(&path), self.use_file(&format!("{path}.blob")))
        else {
            self.report.todo(
                Fix::Parts,
                "Parts whose mesh isn't in the mod were left out. They belong to the old game or another mod",
                file,
            );
            return None;
        };
        let read = || -> Result<(V, RawMesh), String> {
            let src = self.m.source.text(&msh).ok_or("can't read it")?;
            let bytes = self.m.source.read(&blob).ok_or("can't read its .blob")?;
            Ok((self.m.run(&msh)?, RawMesh::read(&src, &bytes)?))
        };
        let (data, mut raw) = match read() {
            Ok(r) => r,
            Err(e) => {
                let what = format!("{file}: {e}");
                self.report.todo(
                    Fix::Parts,
                    "Meshes that couldn't be read were left out",
                    &what,
                );
                return None;
            }
        };
        // TPF3 has one order for everything in the blob, and keeps materials and
        // animations in the model.
        let place = |n: &str| {
            ["position", "uv0", "normal", "tangent", "uv1"]
                .iter()
                .position(|o| *o == n)
        };
        raw.attrs.retain(|a| place(&a.name).is_some());
        raw.attrs.sort_by_key(|a| place(&a.name));
        for s in &mut raw.submeshes {
            s.indices.retain(|(n, _)| place(n).is_some());
            s.indices.sort_by_key(|(n, _)| place(n));
            s.extra.clear();
        }
        raw.extra.clear();
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        if let Some(p) = raw.attr("position") {
            for v in p.data.chunks_exact(p.num_comp.max(3)) {
                for i in 0..3 {
                    lo[i] = lo[i].min(v[i] as f64);
                    hi[i] = hi[i].max(v[i] as f64);
                }
            }
        }
        let tangents = raw.attr("tangent").is_some_and(|t| !t.is_empty())
            && raw.submeshes.iter().all(|s| s.get("tangent").is_some());
        let (text, bytes) = raw.write();
        let (h, twin) = self.twin("msh/", &[text.as_bytes(), &bytes], "");
        let name = twin.unwrap_or_else(|| {
            let name = self.name("msh/", file, ".msh");
            self.files.push((format!("{name}.blob"), bytes));
            self.files.push((name.clone(), text.into_bytes()));
            self.same.insert(("msh/".into(), h), name.clone());
            name
        });
        Some(Mesh {
            name,
            parts: raw.submeshes.len(),
            tangents,
            data,
            lo,
            hi,
        })
    }

    // ----- Textures and materials -----

    /// The mod's own file for a texture. Materials may name a `.tga` that is a `.dds`.
    fn texture_file(&self, file: &str) -> Option<String> {
        let path = format!("res/textures/{file}");
        let bare = path.rsplit_once('.').map_or(path.as_str(), |(b, _)| b);
        std::iter::once(path.clone())
            .chain([".dds", ".tga", ".png", ".hdr"].map(|e| format!("{bare}{e}")))
            .find_map(|p| self.m.source.find(&p).map(String::from))
    }

    /// The new path of a texture, as a material writes it.
    fn texture(&mut self, file: &str, map: &str) -> Option<String> {
        let role = Role::of(map);
        let own = self.texture_file(file);
        let shared = plain(stem(file));
        if matches!(
            shared.as_str(),
            "dirt_albedo" | "dirt_normal" | "rust_albedo" | "rust_normal"
        ) && (own.is_none() || self.opt.game_dirt)
        {
            if own.is_some() {
                self.report.game_dirt = true;
            }
            return Some(format!("::/vehicle/shared/mat/tex/{shared}.dds"));
        }
        let k = (key(own.as_deref().unwrap_or(file)), role);
        if let Some(t) = self.textures.get(&k) {
            return t.clone();
        }
        let made = match own {
            None => {
                self.report.todo(
                    Fix::Materials,
                    "Textures that aren't in the mod. The materials use a stand-in until you choose another",
                    file,
                );
                None
            }
            Some(own) => self.make_texture(&own, role),
        };
        self.textures.insert(k, made.clone());
        made
    }

    fn make_texture(&mut self, own: &str, role: Role) -> Option<String> {
        self.used.insert(own.to_string());
        let bytes = self.m.source.read(own)?;
        let hdr = own.to_lowercase().ends_with(".hdr");
        let (h, twin) = self.twin("mat/tex/", &[&bytes], role);
        let path = twin.unwrap_or_else(|| {
            let name = self.name("mat/tex/", own, if hdr { ".hdr" } else { ".dds" });
            self.jobs.push(Job {
                to: name.clone(),
                from: own.to_string(),
                what: if hdr {
                    Work::Copy
                } else {
                    Work::Picture {
                        role,
                        flip_gloss: self.opt.flip_gloss,
                    }
                },
            });
            self.same.insert(("mat/tex/".into(), h), name.clone());
            name
        });
        if hdr {
            self.report.todo(
                Fix::Materials,
                "Glow textures in .hdr, kept as they are. Whether TPF3 reads them isn't known",
                own,
            );
        }
        Some(path["mat/".len()..].to_string())
    }

    /// Whether the alpha of a texture is put to use.
    fn clearness(&mut self, file: &str) -> Option<Clear> {
        let own = self.texture_file(file)?;
        if let Some(c) = self.clear.get(&own) {
            return Some(*c);
        }
        let c = pictures::clearness(&self.m.source.read(&own)?, &own).ok()?;
        self.clear.insert(own, c);
        Some(c)
    }

    /// The new path of a material, as a model writes it. `flat` is for a mesh without
    /// tangents, which can't take a normal map.
    fn material(&mut self, file: &str, flat: bool) -> String {
        let k = (key(file), flat);
        if let Some(m) = self.materials.get(&k) {
            return m.clone();
        }
        let made = self.make_material(file, flat);
        self.materials.insert(k, made.clone());
        made
    }

    fn make_material(&mut self, file: &str, flat: bool) -> String {
        let path = format!("res/models/material/{file}");
        let old = match self.use_file(&path) {
            Some(p) => self.m.run(&p),
            None if GAME_MATERIALS.contains(&key(file).as_str()) => {
                return format!("::/{}", key(file));
            }
            None => Err("it isn't in the mod".into()),
        };
        let old = old.unwrap_or_else(|e| {
            let what = format!("{file}: {e}");
            self.report.todo(
                Fix::Materials,
                "Materials that couldn't be read. A plain one stands in",
                &what,
            );
            V::Nil
        });
        let new = self.new_material(&old, file, flat);
        self.put("mat/", file, ".mtl", new.to_file().into_bytes())
    }

    fn new_material(&mut self, old: &V, file: &str, flat: bool) -> V {
        let params = old.get("params").cloned().unwrap_or_default();
        let picture = |map: &str| -> Option<String> {
            params
                .at(&[map, "fileName"])
                .and_then(V::text)
                // Some exporters write a bare ".tga" for none.
                .filter(|f| !stem(f).is_empty())
                .map(String::from)
        };
        let named = old.get("type").and_then(V::text).unwrap_or("PHYSICAL");
        let mut kind = named.to_string();
        if !material::is_known(&kind) {
            kind = if kind.contains("TRANSPARENT") {
                "PHYS_TRANSPARENT"
            } else {
                "PHYSICAL"
            }
            .into();
            if old != &V::Nil {
                let what = format!("{file} ({named})");
                self.report.todo(
                    Fix::Materials,
                    "Material types that TPF3 doesn't have. The nearest one was chosen",
                    &what,
                );
            }
        }
        // Many old mods gave solid bodywork a see-through material. What counts is
        // whether the texture is clear anywhere.
        let colour = picture("map_albedo_opacity").or_else(|| picture("map_albedo"));
        let mut clear = None;
        if kind.starts_with("PHYS_TRANSPARENT") {
            clear = colour.as_deref().and_then(|f| self.clearness(f));
            let solid = kind.replacen("PHYS_TRANSPARENT", "PHYSICAL", 1);
            if clear == Some(Clear::No) && material::is_known(&solid) {
                kind = solid;
                self.report.made_solid += 1;
            }
        }
        if flat && kind.contains("_NRML_MAP") {
            let without = if kind.starts_with("PHYS_TRANSPARENT") {
                "PHYS_TRANSPARENT"
            } else {
                "PHYSICAL"
            };
            kind = without.into();
            self.report.todo(
                Fix::Materials,
                "Meshes without tangents can't take a normal map, so theirs were left out",
                file,
            );
        }
        let info = self.catalog.get(&kind).cloned();
        let maps = info.map(|t| t.maps).unwrap_or_default();
        let takes = |m: &str| maps.iter().any(|x| x == m);

        let mut new = V::Map(BTreeMap::new());
        for map in &maps {
            let written = match map.as_str() {
                "map_albedo" | "map_albedo_opacity" => colour.clone(),
                m => picture(m),
            };
            let chosen = written.as_deref().and_then(|f| self.texture(f, map));
            let stand_in = match map.as_str() {
                "map_albedo" | "map_albedo_opacity" => Some(NO_ALBEDO),
                "map_metal_gloss_ao" => Some(NO_SURFACE),
                "map_normal" => Some(NO_NORMAL),
                _ => None,
            };
            let Some(chosen) = chosen.or_else(|| stand_in.map(String::from)) else {
                continue;
            };
            let old = params
                .get(map)
                .or_else(|| params.get("map_albedo"))
                .or_else(|| params.get("map_albedo_opacity"));
            let mut s = V::map([("fileName", V::Str(chosen)), ("type", V::s("TWOD"))]);
            for (k, usual) in [
                ("magFilter", "LINEAR"),
                ("minFilter", "LINEAR_MIPMAP_LINEAR"),
                ("wrapS", "CLAMP_TO_EDGE"),
                ("wrapT", "CLAMP_TO_EDGE"),
            ] {
                if let Some(v) = old.and_then(|o| o.get(k)).filter(|v| **v != V::s(usual)) {
                    s.set(k, v.clone());
                }
            }
            if map.contains("normal") {
                s.set("redGreen", V::Bool(true));
            }
            let sampler = match map.as_str() {
                "map_op_1" => "opTex1".to_string(),
                "map_op_2" => "opTex2".to_string(),
                m => self.catalog.sampler(m).0,
            };
            new.set(
                map,
                V::map([("fragmentSamplers", V::Map([(sampler, s)].into()))]),
            );
        }

        let info = self.catalog.get(&kind).cloned();
        for setting in material::SETTINGS {
            let Some(mut old) = params.get(setting.name).cloned() else {
                continue;
            };
            let fits = info.as_ref().is_some_and(|i| i.takes_setting(setting.name));
            if !fits || (setting.name == "alpha_test" && !takes("map_albedo_opacity")) {
                continue;
            }
            match setting.name {
                // One number in the old games, a list in TPF3.
                "color_blend" => {
                    if let Some(n) = old.take("albedoScale") {
                        old.set("albedoScales", V::List(vec![n]));
                    }
                }
                "emissive_scale" => {
                    // Lamps always glowed. Without hours TPF3 follows the daylight.
                    old.set("fromTime", V::Num(0.0));
                    old.set("toTime", V::Num(24.0));
                }
                _ => {}
            }
            let mut kept = V::Map(BTreeMap::new());
            for f in setting.fields {
                if let Some(v) = old.take(f.key).filter(|v| !v.is_empty()) {
                    kept.set(f.key, v);
                }
            }
            if !kept.is_empty() {
                let group = if setting.vertex {
                    "vertexProperties"
                } else {
                    "fragmentProperties"
                };
                new.set(setting.name, V::map([(group, V::List(vec![kept]))]));
            }
        }
        if takes("map_albedo_opacity") {
            let says = |k: &str| {
                params
                    .at(&["alpha_test", k])
                    .and_then(V::bool)
                    .unwrap_or(false)
            };
            if !says("cutout") && !says("sorted") {
                // TPF3 wants one or the other.
                let glass = clear != Some(Clear::Holes);
                let mut how = V::map([("cutout", V::Bool(!glass)), ("sorted", V::Bool(glass))]);
                if glass {
                    how.set("disableDepthAndNormalWrite", V::Bool(true));
                }
                new.set(
                    "alpha_test",
                    V::map([("fragmentProperties", V::List(vec![how]))]),
                );
            }
        }
        new.set(
            "light_receiver",
            V::map([(
                "fragmentProperties",
                V::List(vec![V::map([
                    ("isLegacyMaterial", V::Bool(true)),
                    ("lightMask", V::Num(2.0)),
                ])]),
            )]),
        );
        let order = old
            .get("order")
            .or_else(|| params.get("order"))
            .and_then(V::num)
            .unwrap_or(0.0);
        V::map([
            ("order", V::Num(order)),
            ("params", new),
            ("type", V::Str(kind)),
        ])
    }

    // ----- Animations -----

    /// The animations of a node, and how long the doors take to open and close.
    fn new_animations(&mut self, old: &V, doors: &mut [f64; 2]) -> V {
        let mut new = V::Map(BTreeMap::new());
        let V::Map(events) = old else { return new };
        for (event, a) in events {
            let mut a = a.clone();
            let mut long = 0.0;
            if a.get("type").and_then(V::text) == Some("FILE_REF") {
                let id = a.at(&["params", "id"]).and_then(V::text).unwrap_or("");
                let id = id.to_string();
                let Some((path, length)) = self.animation(&id) else {
                    continue;
                };
                long = length;
                a.set("params", V::map([("id", V::Str(path))]));
            } else {
                let mut frames = a
                    .at(&["params", "keyframes"])
                    .map(V::list)
                    .unwrap_or_default()
                    .to_vec();
                let time = |f: &V| f.get("time").and_then(V::num).unwrap_or(0.0);
                match frames.first().map(&time) {
                    None => continue,
                    Some(t) if t > 0.0 => {
                        // TPF3 needs one at the start.
                        let mut first = frames[0].clone();
                        first.set("time", V::Num(0.0));
                        frames.insert(0, first);
                    }
                    _ => {}
                }
                long = frames.iter().map(time).fold(long, f64::max);
                if let Some(p) = a.get_mut("params") {
                    p.set("keyframes", V::List(frames));
                }
            }
            for (i, start) in ["open_", "close_"].iter().enumerate() {
                if event.starts_with(start) {
                    doors[i] = doors[i].max(long);
                }
            }
            if a.get("forward") == Some(&V::Bool(true)) {
                a.take("forward");
            }
            new.set(event, a);
        }
        new
    }

    fn animation(&mut self, file: &str) -> Option<(String, f64)> {
        let k = key(file);
        if let Some(a) = self.animations.get(&k) {
            return a.clone();
        }
        let made = match self.use_file(&format!("res/models/animation/{file}")) {
            None => {
                self.report.todo(
                    Fix::Parts,
                    "Animations that aren't in the mod were left out",
                    file,
                );
                None
            }
            Some(p) => match self.m.run(&p) {
                Ok(mut v) => {
                    let times = v.get("times").map(V::numbers).unwrap_or_default();
                    let long = times.iter().copied().fold(0.0, f64::max);
                    if times.first().is_some_and(|t| *t > 0.0) {
                        if let V::Map(m) = &mut v {
                            for list in m.values_mut() {
                                if let V::List(l) = list {
                                    if l.len() == times.len() {
                                        l.insert(0, l[0].clone());
                                    }
                                }
                            }
                        }
                        let from_start = std::iter::once(0.0).chain(times).collect::<Vec<_>>();
                        v.set("times", V::nums(&from_start));
                    }
                    let name = self.put("ani/", file, ".ani", v.to_file().into_bytes());
                    Some((name, long))
                }
                Err(e) => {
                    let what = format!("{file}: {e}");
                    self.report.todo(
                        Fix::Parts,
                        "Animations that couldn't be read were left out",
                        &what,
                    );
                    None
                }
            },
        };
        self.animations.insert(k, made.clone());
        made
    }

    // ----- Nodes -----

    fn group(&mut self, file: &str) -> Option<V> {
        let k = key(file);
        if let Some(g) = self.groups.get(&k) {
            return g.clone();
        }
        let g = self
            .use_file(&format!("res/models/group/{file}"))
            .and_then(|p| self.m.run(&p).ok());
        if g.is_none() {
            self.report.todo(
                Fix::Parts,
                "Groups of parts that couldn't be read were left out",
                file,
            );
        }
        self.groups.insert(k, g.clone());
        g
    }

    /// Give a node its mesh and materials. `config` picks among the materials that
    /// TPF1 kept in the mesh.
    fn dress(
        &mut self,
        node: &mut V,
        file: &str,
        given: Option<&V>,
        config: usize,
        doors: &mut [f64; 2],
    ) {
        let Some(mesh) = self.mesh(file) else { return };
        let mut wanted: Vec<String> = match given {
            Some(m) => m
                .list()
                .iter()
                .filter_map(V::text)
                .map(String::from)
                .collect(),
            None => {
                let rows = mesh.data.get("matConfigs").map(V::list).unwrap_or_default();
                let row = rows.get(config).or(rows.first());
                mesh.data
                    .get("subMeshes")
                    .map(V::list)
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| {
                        let pick = row.and_then(|r| r.list().get(i)?.index()).unwrap_or(0);
                        let all = s.get("materials")?.list();
                        all.get(pick).or(all.first())?.text().map(String::from)
                    })
                    .collect()
            }
        };
        if wanted.is_empty() {
            wanted.push("missing.mtl".into());
        }
        // One for each part of the mesh; the old games didn't mind a list too short.
        while wanted.len() < mesh.parts {
            wanted.push(wanted[wanted.len() - 1].clone());
        }
        wanted.truncate(mesh.parts.max(1));
        let materials = wanted
            .iter()
            .map(|m| V::Str(self.material(m, !mesh.tangents)))
            .collect();
        node.set("mesh", V::Str(mesh.name.clone()));
        node.set("materials", V::List(materials));
        if given.is_none() {
            if let Some(a) = mesh.data.get("animations").cloned() {
                let a = self.new_animations(&a, doors);
                if !a.is_empty() {
                    node.set("animations", a);
                }
            }
        }
    }

    /// A node of TPF2's layout.
    fn new_node(
        &mut self,
        old: &V,
        root: bool,
        level: &mut Level,
        names: &mut BTreeSet<String>,
        doors: &mut [f64; 2],
    ) -> V {
        let mesh = old.get("mesh").and_then(V::text).map(String::from);
        let given = old
            .get("name")
            .and_then(V::text)
            .filter(|n| !n.trim().is_empty());
        let wanted = if root {
            ROOT.to_string()
        } else {
            match (given, &mesh) {
                (Some(n), _) => without_level(&node_name(n)),
                (None, Some(m)) => without_level(&node_name(stem(m))),
                _ => "node".into(),
            }
        };
        let name = unique(names, wanted);
        level.names.push(name.clone());
        level
            .files
            .push(mesh.as_deref().map(key).unwrap_or_default());
        let transf = old.get("transf").and_then(V::matrix).unwrap_or(IDENTITY);
        let mut new = V::map([("name", V::Str(name)), ("transf", V::nums(&transf))]);
        if let Some(m) = mesh.filter(|m| !m.is_empty()) {
            let none = empty();
            let given = old.get("materials").unwrap_or(&none);
            // An empty list means the mesh's own.
            let given = Some(given).filter(|g| !g.is_empty());
            self.dress(&mut new, &m, given, 0, doors);
        }
        if let Some(a) = old.get("animations") {
            let a = self.new_animations(a, doors);
            if !a.is_empty() {
                new.set("animations", a);
            }
        }
        if old.get("skin").is_some() || old.get("skinWeights").is_some() {
            let what = new.get("name").and_then(V::text).unwrap_or("").to_string();
            self.report
                .todo(Fix::Parts, "Parts bent by a skeleton were left out", &what);
        }
        let children: Vec<V> = old
            .get("children")
            .map(V::list)
            .unwrap_or_default()
            .iter()
            .map(|c| self.new_node(c, false, level, names, doors))
            .collect();
        if !children.is_empty() {
            new.set("children", V::List(children));
        }
        new
    }

    /// A child of TPF1's layout: a mesh, or a group file with children of its own.
    fn new_child(
        &mut self,
        old: &V,
        config: usize,
        level: &mut Level,
        names: &mut BTreeSet<String>,
        doors: &mut [f64; 2],
    ) -> V {
        let file = old.get("id").and_then(V::text).unwrap_or("").to_string();
        let name = unique(names, without_level(&node_name(stem(&file))));
        level.names.push(name.clone());
        level.files.push(key(&file));
        let transf = old.get("transf").and_then(V::matrix).unwrap_or(IDENTITY);
        let mut new = V::map([("name", V::Str(name)), ("transf", V::nums(&transf))]);
        if file.to_lowercase().ends_with(".grp") {
            if let Some(g) = self.group(&file) {
                let children = self.new_children(&g, config, level, names, doors);
                new.set("children", V::List(children));
            }
        } else if !file.is_empty() {
            self.dress(&mut new, &file, None, config, doors);
        }
        new
    }

    /// The children of a TPF1 level of detail or group. A row of `matConfigs` says for
    /// each child which of its own rows to use.
    fn new_children(
        &mut self,
        old: &V,
        config: usize,
        level: &mut Level,
        names: &mut BTreeSet<String>,
        doors: &mut [f64; 2],
    ) -> Vec<V> {
        let rows = old.get("matConfigs").map(V::list).unwrap_or_default();
        let row = rows.get(config).or(rows.first());
        old.get("children")
            .map(V::list)
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let config = row.and_then(|r| r.list().get(i)?.index()).unwrap_or(0);
                self.new_child(c, config, level, names, doors)
            })
            .collect()
    }

    /// Every level of detail of a model, nearest first.
    fn new_levels(&mut self, data: &V, doors: &mut [f64; 2]) -> Vec<(V, Level, usize)> {
        let mut out = Vec::new();
        for (i, l) in data
            .get("lods")
            .map(V::list)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let mut level = Level::default();
            let mut names = BTreeSet::new();
            let node = match l.get("node") {
                Some(n @ V::Map(_)) => self.new_node(n, true, &mut level, &mut names, doors),
                other => {
                    // TPF1's list of children, or a list of nodes without a root.
                    let mut root = V::map([("name", V::s(ROOT)), ("transf", V::nums(&IDENTITY))]);
                    level.names.push(ROOT.into());
                    level.files.push(String::new());
                    names.insert(ROOT.into());
                    let children = match other {
                        Some(V::List(nodes)) => nodes
                            .iter()
                            .map(|n| self.new_node(n, false, &mut level, &mut names, doors))
                            .collect(),
                        _ => self.new_children(l, 0, &mut level, &mut names, doors),
                    };
                    root.set("children", V::List(children));
                    root
                }
            };
            let from = l.get("visibleFrom").and_then(V::num).unwrap_or(0.0);
            let to = l.get("visibleTo").and_then(V::num).unwrap_or(0.0);
            let lod = V::map([
                ("node", node),
                ("visibleFrom", V::Num(from)),
                ("visibleTo", V::Num(to)),
            ]);
            out.push((lod, level, i));
        }
        let far = |l: &(V, Level, usize)| l.0.get("visibleTo").and_then(V::num).unwrap_or(0.0);
        out.sort_by(|a, b| far(a).total_cmp(&far(b)));
        // Each has to begin where the one before ends.
        let mut last = 0.0;
        for (lod, ..) in &mut out {
            let n = |k: &str| lod.get(k).and_then(V::num).unwrap_or(0.0);
            let to = if n("visibleTo") <= last {
                last + 1.0
            } else {
                n("visibleTo")
            };
            lod.set("visibleFrom", V::Num(last));
            lod.set("visibleTo", V::Num(to));
            last = to;
        }
        out
    }

    fn box_around(data: &V) -> (V, V) {
        let bounds = data.get("boundingInfo").cloned().unwrap_or_default();
        let corner = |k: &str| {
            let n = bounds.get(k).map(V::numbers).unwrap_or_default();
            <[f64; 3]>::try_from(n).unwrap_or([0.0; 3])
        };
        let (lo, hi) = (corner("bbMin"), corner("bbMax"));
        let given = data.get("collider");
        let kind = given.and_then(|c| c.get("type")).and_then(V::text);
        let collider = match (given, kind) {
            (Some(c), Some(k)) if k != "MESH" => c.clone(),
            _ => {
                let mut at = IDENTITY;
                for i in 0..3 {
                    at[12 + i] = (lo[i] + hi[i]) / 2.0;
                }
                let half: Vec<f64> = (0..3).map(|i| (hi[i] - lo[i]) / 2.0).collect();
                V::map([
                    ("params", V::map([("halfExtents", V::nums(&half))])),
                    ("transf", V::nums(&at)),
                    ("type", V::s("BOX")),
                ])
            }
        };
        let bounds = V::map([("bbMin", V::nums(&lo)), ("bbMax", V::nums(&hi))]);
        (bounds, collider)
    }

    // ----- Vehicles -----

    /// A model that only shows a load: no more than its nodes.
    fn load_model(&mut self, file: &str) -> Option<String> {
        let k = key(file);
        if let Some(l) = self.loads.get(&k) {
            return l.clone();
        }
        // Before converting it, so a model that names itself ends.
        self.loads.insert(k.clone(), None);
        let path = self.use_file(&format!("{MODELS}{file}"))?;
        let data = match self.m.run(&path) {
            Ok(d) => d,
            Err(e) => {
                let what = format!("{file}: {e}");
                self.report.todo(
                    Fix::Loads,
                    "Loads that couldn't be read were left out",
                    &what,
                );
                return None;
            }
        };
        let before = self.report.todo.clone();
        let levels = self.new_levels(&data, &mut [0.0; 2]);
        let (bounds, collider) = Self::box_around(&data);
        let mut lods: Vec<V> = levels.into_iter().map(|(l, ..)| l).collect();
        let shows = |l: &V| {
            l.get("node")
                .is_some_and(|n| any_node(n, &|n| n.get("mesh").is_some()))
        };
        if !lods.iter().any(shows) {
            // The load as a whole is reported, not each thing it lacks.
            self.report.todo = before;
            return None;
        }
        // It is in a folder of its own, and `../` isn't allowed.
        fn from_anywhere(n: &mut V, folder: &str) {
            let full = |v: &mut V| {
                if let V::Str(s) = v {
                    if !s.starts_with("::") {
                        *s = format!("/{folder}/{s}");
                    }
                }
            };
            if let Some(m) = n.get_mut("mesh") {
                full(m);
            }
            if let Some(m) = n.get_mut("materials") {
                m.list_mut().iter_mut().for_each(full);
            }
            if let Some(V::Map(a)) = n.get_mut("animations") {
                a.values_mut()
                    .filter_map(|a| a.get_mut("params")?.get_mut("id"))
                    .for_each(full);
            }
            if let Some(c) = n.get_mut("children") {
                c.list_mut()
                    .iter_mut()
                    .for_each(|c| from_anywhere(c, folder));
            }
        }
        for l in &mut lods {
            if let Some(n) = l.get_mut("node") {
                from_anywhere(n, &self.folder);
            }
        }
        let new = V::map([
            ("boundingInfo", bounds),
            ("collider", collider),
            ("lods", V::List(lods)),
            ("metadata", V::Map(BTreeMap::new())),
            ("version", V::Num(2.0)),
        ]);
        let name = self.put("load/", file, ".mdl", new.to_file().into_bytes());
        let name = self.full_path(&name);
        self.loads.insert(k, Some(name.clone()));
        Some(name)
    }

    /// The slots of `cargoSlotProvider` whose models are in the mod, and the new number
    /// of each old one.
    fn slots(&mut self, meta: &V, names: &[String]) -> (Vec<V>, HashMap<usize, usize>) {
        let mut out = Vec::new();
        let mut moved = HashMap::new();
        let old = meta.at(&["cargoSlotProvider", "slots"]).map(V::list);
        for (i, s) in old.unwrap_or_default().iter().enumerate() {
            let mut models = Vec::new();
            for m in s.get("models").map(V::list).unwrap_or_default() {
                let Some(file) = m.text() else { continue };
                match self.load_model(file) {
                    Some(p) => models.push(V::Str(p)),
                    None if file.starts_with('#') => models.push(V::s(file)),
                    None => self.report.todo(
                        Fix::Loads,
                        "Loads made of the old game's own cargo models don't show any more",
                        file,
                    ),
                }
            }
            if models.is_empty() {
                continue;
            }
            let group = s
                .get("group")
                .and_then(V::index)
                .and_then(|i| names.get(i))
                .map_or(ROOT, String::as_str);
            let transf = s.get("transf").and_then(V::matrix).unwrap_or(IDENTITY);
            moved.insert(i, out.len());
            out.push(V::map([
                ("group", V::s(group)),
                ("models", V::List(models)),
                (
                    "randomId",
                    s.get("randomId").cloned().unwrap_or(V::Num(0.0)),
                ),
                ("transf", V::nums(&transf)),
            ]));
        }
        (out, moved)
    }

    /// `compartments`, and the `loadIndicator` that shows what is in them.
    fn compartments(
        &mut self,
        v: &Vehicle,
        names: &[String],
        heaps: &BTreeMap<usize, V>,
    ) -> (V, Option<V>) {
        let meta = v.data.get("metadata").cloned().unwrap_or_default();
        let transport = meta.get("transportVehicle").cloned().unwrap_or_default();
        let (mut slots, mut moved) = (Vec::new(), None);
        let mut shown: Vec<V> = Vec::new();
        let mut compartments = Vec::new();
        for ways in cargo::loads(&transport) {
            // Several cargoes at once become compartments of their own, if there is
            // only one way to load it.
            let ways: Vec<Vec<cargo::Load>> = match &ways[..] {
                [one] if one.entries.len() > 1 => one
                    .entries
                    .iter()
                    .map(|e| {
                        vec![cargo::Load {
                            entries: vec![e.clone()],
                            hidden: one.hidden.clone(),
                        }]
                    })
                    .collect(),
                _ => vec![ways],
            };
            for ways in ways {
                let mut configs: Vec<V> = Vec::new();
                for way in ways {
                    let Some(e) = way.entries.first() else {
                        continue;
                    };
                    if way.entries.len() > 1 {
                        self.report.todo(
                            Fix::Details,
                            "TPF3 takes one cargo for each way of loading. Only the first was kept",
                            &v.name,
                        );
                    }
                    let kind = e.get("type").and_then(V::text).unwrap_or("PASSENGERS");
                    let (types, known) = cargo::type_set(kind);
                    if !known {
                        self.report.todo(
                            Fix::Details,
                            "Cargo that TPF3 doesn't have. The vehicle takes any normal cargo instead",
                            kind,
                        );
                    }
                    let old = e.get("capacity").and_then(V::num).unwrap_or(0.0);
                    // The game counts in fours.
                    let capacity = (old / 4.0 + 0.5).floor() * 4.0;
                    let capacity = if old > 0.0 { capacity.max(4.0) } else { 0.0 };
                    let picture = if let Some(b) = e.get("cargoBay") {
                        cargo::bay(b, |i| names.get(i).cloned()).map(|b| V::map([("cargoBay", b)]))
                    } else if let Some(c) = e.at(&["customCargoModels", "configurations"]) {
                        let moved = moved.get_or_insert_with(|| {
                            let (s, m) = self.slots(&meta, names);
                            slots = s;
                            m
                        });
                        let configurations: Vec<V> = c
                            .list()
                            .iter()
                            .map(|c| {
                                let levels = c.get("slotLevels").unwrap_or(c).list().iter();
                                V::List(
                                    levels
                                        .map(|l| {
                                            V::List(
                                                l.list()
                                                    .iter()
                                                    .filter_map(|n| moved.get(&n.index()?))
                                                    .map(|n| V::Num(*n as f64))
                                                    .collect(),
                                            )
                                        })
                                        .collect(),
                                )
                            })
                            .collect();
                        let any = configurations
                            .iter()
                            .any(|c| c.list().iter().any(|l| !l.is_empty()));
                        any.then(|| {
                            V::map([(
                                "cargoSlots",
                                V::map([
                                    ("capacity", V::Num(capacity)),
                                    ("configurations", V::List(configurations)),
                                ]),
                            )])
                        })
                    } else {
                        e.at(&["loadIndicator", "params", "id"])
                            .and_then(V::index)
                            .and_then(|i| heaps.get(&i).cloned())
                    };
                    let indicator = picture.map_or(String::new(), |p| {
                        let i = shown.iter().position(|s| *s == p).unwrap_or_else(|| {
                            shown.push(p);
                            shown.len() - 1
                        });
                        format!("load_{i}")
                    });
                    let hidden = way
                        .hidden
                        .iter()
                        .filter_map(|i| names.get(*i))
                        .map(V::s)
                        .collect();
                    let config = V::map([
                        (
                            "cargoEntry",
                            V::map([
                                ("capacity", V::Num(capacity)),
                                ("cargoTypeSet", types),
                                ("loadIndicator", V::Str(indicator)),
                                ("seats", e.get("seats").cloned().unwrap_or(empty())),
                            ]),
                        ),
                        ("toHide", V::List(hidden)),
                    ]);
                    if !configs.contains(&config) {
                        configs.push(config);
                    }
                }
                if !configs.is_empty() {
                    compartments.push(V::map([("loadConfigs", V::List(configs))]));
                }
            }
        }
        let indicator = (!shown.is_empty()).then(|| {
            let configs = shown
                .into_iter()
                .enumerate()
                .map(|(i, s)| (format!("load_{i}"), s))
                .collect();
            V::map([("configs", V::Map(configs)), ("slots", V::List(slots))])
        });
        (V::List(compartments), indicator)
    }

    /// TPF1 showed a load as a mesh that rises. TPF3 has heaps of its own for that, so
    /// the mesh goes and its outline stays: the box to fill, by the old number.
    fn heaps(&mut self, data: &V) -> BTreeMap<usize, V> {
        let mut out = BTreeMap::new();
        let entries = data
            .at(&["metadata", "transportVehicle", "capacities"])
            .map(V::list)
            .unwrap_or_default();
        let lods = data.get("lods").map(V::list).unwrap_or_default();
        for e in entries {
            let Some(p) = e.at(&["loadIndicator", "params"]) else {
                continue;
            };
            let Some(id) = p.get("id").and_then(V::index) else {
                continue;
            };
            let rise = p.get("maxHeight").and_then(V::num).unwrap_or(1.0);
            let child = lods
                .iter()
                .filter_map(|l| l.get("children")?.list().get(id))
                .next_back();
            let Some(child) = child.cloned() else {
                continue;
            };
            let file = child.get("id").and_then(V::text).unwrap_or("");
            let Some(mesh) = self.mesh(file) else {
                continue;
            };
            let at = child.get("transf").and_then(V::matrix).unwrap_or(IDENTITY);
            let lo: Vec<f64> = (0..3).map(|i| mesh.lo[i] + at[12 + i]).collect();
            let mut hi: Vec<f64> = (0..3).map(|i| mesh.hi[i] + at[12 + i]).collect();
            hi[2] = lo[2] + rise.max(0.1);
            let bay = V::map([
                ("bbMin", V::nums(&lo)),
                ("bbMax", V::nums(&hi)),
                ("childId", V::Num(0.0)),
                ("type", V::s("LEVEL")),
            ]);
            if let Some(b) = cargo::bay(&bay, |_| Some(ROOT.into())) {
                out.insert(id, V::map([("cargoBay", b)]));
            }
        }
        out
    }

    fn sound(&mut self, v: &Vehicle) -> Option<V> {
        let name = v.sound.as_ref()?;
        let u = self
            .m
            .sounds
            .iter()
            .find(|u| u.name.eq_ignore_ascii_case(name))?;
        let chosen = self.opt.sounds.get(&u.name.to_lowercase()).cloned();
        let game = |n: &str| sounds::game_set(n);
        let set = match (&chosen, &u.plan) {
            (Some(n), _) => game(n),
            (None, SoundPlan::Own) => self.sound_set(name).or_else(|| game(u.stand_in)),
            (None, SoundPlan::Game) => game(&name.to_lowercase()),
            (None, _) => {
                self.report.todo(
                    Fix::Sounds,
                    "Sound sets that are missing or couldn't be converted. One of the game's is used",
                    name,
                );
                game(u.stand_in)
            }
        }?;
        let mut new = V::map([("soundSet", V::map([("name", V::Str(set))]))]);
        let horn = v
            .data
            .at(&["metadata", "railVehicle", "soundSet", "horn"])
            .and_then(V::text)
            .filter(|h| !h.is_empty())
            .map(String::from);
        if let Some(h) = horn {
            match self.wav(&h) {
                Some(p) => {
                    let p = if p.starts_with("::") {
                        p
                    } else {
                        format!("sound/{p}")
                    };
                    new.set("effects", V::map([("horn", V::List(vec![V::Str(p)]))]));
                }
                None => self.report.todo(
                    Fix::Sounds,
                    "Horns that are in neither the mod nor TPF3 were left out",
                    &h,
                ),
            }
        }
        Some(new)
    }

    /// The new path of a sound, as a sound set writes it.
    fn wav(&mut self, file: &str) -> Option<String> {
        let k = key(file);
        if let Some(w) = self.wavs.get(&k) {
            return w.clone();
        }
        let made = match self.use_file(&format!("res/audio/effects/{file}")) {
            Some(own) => {
                let bytes = self.m.source.read(&own).unwrap_or_default();
                let (h, twin) = self.twin("sound/", &[&bytes], "");
                let name = twin.unwrap_or_else(|| {
                    let name = self.name("sound/", file, ".wav");
                    self.jobs.push(Job {
                        to: name.clone(),
                        from: own,
                        what: Work::Sound,
                    });
                    self.same.insert(("sound/".into(), h), name.clone());
                    name
                });
                Some(name["sound/".len()..].to_string())
            }
            None => sounds::stock_sound(file),
        };
        self.wavs.insert(k, made.clone());
        made
    }

    fn sound_set(&mut self, name: &str) -> Option<String> {
        let k = name.to_lowercase();
        if let Some(s) = self.sets.get(&k) {
            return s.clone();
        }
        let m = self.m;
        let made = m.own_set(name).and_then(|path| {
            self.used.insert(path.clone());
            let c = match m.convert_set(&path, |f| self.wav(f)) {
                Ok(c) => c,
                Err(e) => {
                    let what = format!("{name}: {e}");
                    self.report.todo(
                        Fix::Sounds,
                        "Sound sets that are missing or couldn't be converted. One of the game's is used",
                        &what,
                    );
                    return None;
                }
            };
            for n in &c.notes {
                let what = format!("{name}: {n}");
                self.report.todo(
                    Fix::Sounds,
                    "Sound sets that came out simpler than they were",
                    &what,
                );
            }
            self.report.sound_sets += 1;
            let file = self.put("sound/", &path, ".snd.lua", c.text.into_bytes());
            Some(file.trim_end_matches(".lua").to_string())
        });
        self.sets.insert(k, made.clone());
        made
    }

    fn text(&mut self, v: Option<&V>) -> V {
        match v {
            Some(V::Tr(s)) if !s.is_empty() => {
                self.texts.insert(s.clone());
                V::Tr(s.clone())
            }
            Some(V::Str(s)) => V::Str(s.clone()),
            _ => V::s(""),
        }
    }

    fn particles(&mut self, meta: &V, names: &[String], steam: bool) -> Option<V> {
        let old = meta.at(&["particleSystem", "emitters"])?.list();
        let curve = |points: Vec<(f64, V, &str)>| {
            let points = points
                .into_iter()
                .map(|(t, v, e)| V::map([("time", V::Num(t)), ("value", v), ("easing", V::s(e))]));
            V::map([("curve", V::List(points.collect()))])
        };
        let value = |v: V| V::map([("value", v)]);
        let mut out = Vec::new();
        for e in old {
            let position = e
                .get("position")
                .map(V::numbers)
                .filter(|p| p.len() == 3)
                .unwrap_or(vec![0.0; 3]);
            let child = e.get("child").and_then(V::index).unwrap_or(0);
            let id = match (steam, position[2] >= 2.5) {
                (false, _) => "diesel_exhaust",
                (true, true) => "steam_chimney",
                (true, false) => "cylinder",
            };
            let mut new = V::map([
                ("child", V::s(names.get(child).map_or(ROOT, String::as_str))),
                ("position", V::nums(&position)),
                ("particleId", V::s(id)),
                (
                    "shape",
                    V::map([("point", V::map([("maxDir", V::Num(0.8))]))]),
                ),
                ("velocityByDirection", value(V::Num(0.0))),
            ]);
            if let Some(c) = e.get("color") {
                new.set("colorOverLifeTime", curve(vec![(1.0, c.clone(), "Linear")]));
            }
            if let [a, b] = e.get("size01").map(V::numbers).unwrap_or_default()[..] {
                new.set(
                    "sizeOverLifeTime",
                    curve(vec![
                        (0.0, value(V::Num(a)), "Linear"),
                        (1.0, value(V::Num(b)), "EaseOutSqrt"),
                    ]),
                );
            }
            if !steam {
                // Without it the smoke comes out as solid blobs.
                let start = e.get("initialAlpha").and_then(V::num).unwrap_or(1.0);
                new.set(
                    "alphaOverLifeTime",
                    curve(vec![
                        (0.0, V::Num(start.clamp(0.0, 1.0) * 0.3), "Linear"),
                        (1.0, V::Num(0.0), "Linear"),
                    ]),
                );
            }
            for k in ["frequency", "velocity"] {
                if let Some(v) = e.get(k) {
                    new.set(k, value(v.clone()));
                }
            }
            if let Some(n) = e.get("lifeTime").and_then(V::num) {
                new.set(
                    "lifeTime",
                    V::map([(
                        "randomMinMax",
                        V::map([("min", V::Num(n / 2.0)), ("max", V::Num(n))]),
                    )]),
                );
            }
            if let Some(d) = e
                .get("velocityDampingFactor")
                .filter(|d| **d != V::Num(2.5))
            {
                new.set("velocityDampingFactor", d.clone());
            }
            out.push(new);
        }
        (!out.is_empty()).then(|| V::map([("emitters", V::List(out))]))
    }

    fn seats(&mut self, meta: &V, names: &[String], v: &Vehicle) -> Option<V> {
        let mut p = meta
            .get("seatProvider")
            .cloned()
            .or_else(|| {
                let seats = meta.at(&["transportVehicle", "seats"])?;
                Some(V::map([("seats", seats.clone())]))
            })
            .filter(|p| !p.is_empty())?;
        let mut seats = p.take("seats").unwrap_or(empty());
        for s in seats.list_mut() {
            let node = s
                .get("group")
                .and_then(V::index)
                .and_then(|i| names.get(i))
                .map_or(ROOT, String::as_str);
            s.set("group", V::s(node));
            let standing = s.take("standing") == Some(V::Bool(true));
            if s.get("animation").is_none() {
                s.set("animation", V::s(if standing { "idle" } else { "sitting" }));
            }
            if s.get("crew") == Some(&V::Bool(false)) {
                s.take("crew");
            }
            if s.get("forward") == Some(&V::Bool(true)) {
                s.take("forward");
            }
        }
        let mut crew = Vec::new();
        for c in p.get("crewModels").map(V::list).unwrap_or_default() {
            let Some(file) = c.text() else { continue };
            // TPF3 keeps the old games' people one folder deeper.
            match key(file).strip_prefix("characters/") {
                Some(f) if self.m.source.find(&format!("{MODELS}{file}")).is_none() => {
                    crew.push(V::Str(
                        format!("::/characters/{}/{}", stem(f), stem(f)) + ".mdl",
                    ));
                }
                _ => self.report.todo(
                    Fix::Details,
                    "Drivers of the mod's own were left out. The game's drive instead",
                    &v.name,
                ),
            }
        }
        Some(V::map([
            ("crewModels", V::List(crew)),
            ("drivingLicense", V::s("RAIL")),
            ("seats", seats),
        ]))
    }

    fn labels(&mut self, meta: &V, names: &[String]) -> Option<V> {
        let mut l = meta
            .get("labelList")
            .or_else(|| meta.at(&["transportVehicle", "labelList"]))
            .filter(|l| l.get("labels").is_some_and(|l| !l.is_empty()))?
            .clone();
        // Labels on the body lean with it.
        let body = names.iter().find(|n| *n == "body").map_or(ROOT, |n| n);
        if let Some(list) = l.get_mut("labels") {
            for l in list.list_mut() {
                let on = match l.get("childId") {
                    Some(V::Num(_)) => l
                        .get("childId")
                        .and_then(V::index)
                        .and_then(|i| names.get(i))
                        .cloned(),
                    Some(V::Str(s)) if !s.is_empty() => {
                        let want = node_name(s);
                        names
                            .iter()
                            .find(|n| **n == want || **n == without_level(&want))
                            .cloned()
                    }
                    _ => None,
                };
                l.set("childId", V::s(on.unwrap_or_else(|| body.to_string())));
            }
        }
        Some(l)
    }

    fn camera(meta: &V, names: &[String]) -> Option<V> {
        let mut c = meta.get("cameraConfig").filter(|c| !c.is_empty())?.clone();
        if let Some(p) = c.get_mut("positions") {
            for p in p.list_mut() {
                if let Some(i) = p.get("group").and_then(V::index) {
                    p.set("group", V::s(names.get(i).map_or(ROOT, String::as_str)));
                }
            }
        }
        Some(c)
    }

    /// Convert one vehicle. `group` is the new file it is listed under.
    pub fn vehicle(&mut self, v: &Vehicle, group: Option<String>) {
        self.used.extend(
            self.m
                .source
                .find(&format!("{MODELS}{}", v.file))
                .map(String::from),
        );
        let old_game = v.game == Game::Tpf1;
        let mut data = v.data.clone();
        let heaps = self.heaps(&data);
        // The numbers of the heaps are places in the list, so they go last.
        if !heaps.is_empty() {
            if let Some(lods) = data.get_mut("lods") {
                for l in lods.list_mut() {
                    let rows = l
                        .get("matConfigs")
                        .and_then(|m| m.list().first())
                        .map(|r| r.list().to_vec())
                        .unwrap_or_default();
                    let keep = |i: &usize| !heaps.contains_key(i);
                    if let Some(V::List(c)) = l.get("children").cloned().as_ref() {
                        let left = (0..c.len()).filter(keep);
                        let row = left
                            .clone()
                            .map(|i| rows.get(i).cloned().unwrap_or(V::Num(0.0)));
                        let row = V::List(vec![V::List(row.collect())]);
                        l.set("children", V::List(left.map(|i| c[i].clone()).collect()));
                        l.set("matConfigs", row);
                    }
                }
            }
        }
        let meta = data.get("metadata").cloned().unwrap_or_default();
        let rail = meta.get("railVehicle").cloned().unwrap_or_default();
        let transport = meta.get("transportVehicle").cloned().unwrap_or_default();
        let mut doors = [0.0; 2];
        let mut levels = self.new_levels(&data, &mut doors);
        // Numbers of nodes count in the first level of the old file.
        let names: Vec<String> = levels
            .iter()
            .find(|l| l.2 == 0)
            .map(|l| l.1.names.clone())
            .unwrap_or_default();

        let configs = rail
            .get("configs")
            .map(V::list)
            .unwrap_or_default()
            .to_vec();
        let mut axles: Vec<String> = Vec::new();
        let mut bogies = Vec::new();
        for (lod, level, was) in &mut levels {
            // One configuration may stand for every level.
            let Some(config) = configs.get(*was).or(configs.first()) else {
                continue;
            };
            let own = configs.len() > *was || level.names.len() == names.len();
            let wheels: Vec<String> = config
                .get("axles")
                .map(V::list)
                .unwrap_or_default()
                .iter()
                .filter_map(|a| a.text().map(key))
                .collect();
            for (name, file) in level.names.iter().zip(&level.files) {
                if !file.is_empty() && wheels.contains(file) && !axles.contains(name) {
                    axles.push(name.clone());
                }
            }
            let mut fake = Vec::new();
            for b in config.get("fakeBogies").map(V::list).unwrap_or_default() {
                let on = b.get("group").and_then(V::index);
                let Some(name) = on.filter(|_| own).and_then(|i| level.names.get(i)) else {
                    continue;
                };
                let mut b = b.clone();
                b.set("group", V::s(name));
                if b.get("upright") == Some(&V::Bool(false)) {
                    b.take("upright");
                }
                fake.push(b);
            }
            bogies.push(V::List(fake));
            let V::Map(fields) = config else { continue };
            for (field, list) in fields {
                if list.is_empty() || matches!(field.as_str(), "axles" | "fakeBogies" | "axleRadii")
                {
                    continue;
                }
                let event = ["front", "back", "inner"].iter().find_map(|end| {
                    let way = field.strip_prefix(end)?;
                    match way {
                        "ForwardParts" => Some(format!("{end}_forward_parts")),
                        "BackwardParts" => Some(format!("{end}_backward_parts")),
                        _ => None,
                    }
                });
                let Some(event) = event else {
                    self.report.todo(
                        Fix::Lights,
                        "Lamps listed the way TPF3 no longer reads are always lit. Set them up again",
                        &v.name,
                    );
                    continue;
                };
                for i in list
                    .list()
                    .iter()
                    .filter_map(V::index)
                    .filter(|i| *i > 0 && own)
                {
                    let Some(node) = level
                        .names
                        .get(i)
                        .and_then(|n| find_node(lod.get_mut("node")?, n))
                    else {
                        continue;
                    };
                    let mut a = node.take("animations").unwrap_or_default();
                    for state in ["on", "off"] {
                        let e = format!("{event}_{state}");
                        a.set(&e, on_the_game(&e));
                    }
                    node.set("animations", a);
                    self.report.lamps += 1;
                }
            }
        }
        // From where on nothing moves any more.
        let moves = |lod: &V| {
            lod.get("node").is_some_and(|n| {
                any_node(n, &|n| {
                    n.get("animations").is_some_and(|a| !a.is_empty())
                        || n.get("name")
                            .and_then(V::text)
                            .is_some_and(|n| axles.iter().any(|a| a == n))
                })
            })
        };
        let still_from = levels
            .iter()
            .take_while(|(lod, ..)| moves(lod))
            .count()
            .max(1);

        let mut new = V::Map(BTreeMap::new());
        let mut availability = meta.get("availability").cloned().unwrap_or_default();
        for k in ["yearFrom", "yearTo"] {
            if availability.get(k).is_none() {
                availability.set(k, V::Num(0.0));
            }
        }
        new.set("availability", availability);
        new.set(
            "cost",
            meta.get("cost")
                .cloned()
                .unwrap_or(V::map([("price", V::Num(-1.0))])),
        );
        let mut care = meta
            .get("maintenance")
            .cloned()
            .unwrap_or(V::map([("runningCosts", V::Num(-1.0))]));
        let lifespan = care.get("lifespan").and_then(V::num).unwrap_or(30.0);
        // Years in TPF1, days since. The game's year has 730.5.
        let days = if lifespan < 300.0 && (old_game || lifespan <= 100.0) {
            lifespan * 730.5
        } else {
            lifespan
        };
        care.set("lifespan", V::Num(days.floor()));
        new.set("maintenance", care);
        let mut name = self.text(meta.at(&["description", "name"]));
        if name.is_empty() {
            name = V::s(&v.name);
        }
        let about = self.text(meta.at(&["description", "description"]));
        new.set(
            "description",
            V::map([("name", name), ("description", about)]),
        );
        let part = |k: &str| {
            meta.at(&["emission", k])
                .and_then(V::num)
                .filter(|n| *n >= 0.0)
        };
        let score = match (
            part("idleEmission"),
            part("powerEmission"),
            part("speedEmission"),
        ) {
            (None, None, None) => V::map([("score", V::Num(-1.0))]),
            (i, p, s) => V::map([
                ("idle", V::Num(i.unwrap_or(0.0))),
                ("power", V::Num(p.unwrap_or(0.0))),
                ("speed", V::Num(s.unwrap_or(0.0))),
            ]),
        };
        new.set(
            "emissions",
            V::map([("noise", score.clone()), ("pollution", score)]),
        );

        let engines: Vec<V> = rail
            .get("engines")
            .map(V::list)
            .unwrap_or_default()
            .iter()
            .filter(|e| !e.is_empty())
            .cloned()
            .collect();
        let speed = rail.get("topSpeed").and_then(V::num).unwrap_or(0.0);
        let weight = rail.get("weight").and_then(V::num).unwrap_or(0.0);
        let electric = engines
            .iter()
            .all(|e| e.get("type").and_then(V::text) == Some("ELECTRIC"));
        let powered = !engines.is_empty();
        new.set(
            "landVehicle",
            V::map([
                ("engines", V::List(engines)),
                // Kilometres an hour in TPF1, metres a second since.
                (
                    "topSpeed",
                    V::Num(if old_game { speed / 3.6 } else { speed }),
                ),
                ("weightEmpty", V::Num((weight * 1000.0).round())),
                ("weightMaxPayload", V::Num(0.0)),
                ("curveSpeedScale", V::Num(1.0)),
                ("brakeDeceleration", V::Num(2.5)),
                ("friction", V::Num(0.02)),
            ]),
        );
        new.set(
            "railVehicle",
            V::map([(
                "config",
                V::map([
                    ("axles", V::List(axles.iter().map(V::s).collect())),
                    ("fakeBogies", V::List(bogies)),
                ]),
            )]),
        );
        new.set(
            "transformatorConfig",
            V::map([
                ("skipFromLod", V::Num(still_from as f64)),
                (
                    "transformator",
                    V::map([("name", V::s("::/vehicle/train/shared/default_train.trf"))]),
                ),
            ]),
        );
        if let Some(s) = self.sound(v) {
            new.set("soundConfig", s);
        }
        let steam = v.engine.as_deref() == Some("STEAM");
        if let Some(p) = self.particles(&meta, &names, steam) {
            new.set("particleSystem", p);
            self.report.smoke += 1;
        }
        if let Some(s) = self.seats(&meta, &names, v) {
            new.set("seatProvider", s);
        }
        if let Some(l) = self.labels(&meta, &names) {
            new.set("labelList", l);
        }
        if let Some(c) = Self::camera(&meta, &names) {
            new.set("cameraConfig", c);
        }

        let (compartments, indicator) = self.compartments(v, &names, &heaps);
        if let Some(i) = indicator {
            new.set("loadIndicator", i);
        }
        let modes = |m: &[&str]| V::List(m.iter().map(|m| V::s(*m)).collect());
        let mut t = V::map([
            ("carrier", V::s("RAIL")),
            ("compartments", compartments),
            ("entrances", empty()),
            ("transportModes", modes(&["TRAIN", "ELECTRIC_TRAIN"])),
            (
                "engineTransportModes",
                match (powered, electric) {
                    (false, _) => empty(),
                    (true, true) => modes(&["ELECTRIC_TRAIN"]),
                    (true, false) => modes(&["TRAIN", "ELECTRIC_TRAIN"]),
                },
            ),
            // Without a tag it is only the heading of its group.
            (
                "filterTags",
                if v.heading {
                    empty()
                } else {
                    V::List(vec![V::s("default")])
                },
            ),
        ]);
        for k in ["multipleUnitOnly", "reversible"] {
            if transport.get(k) == Some(&V::Bool(true)) && !v.heading {
                t.set(k, V::Bool(true));
            }
        }
        for k in ["loadSpeed", "comfortFactor", "priceFactor"] {
            if let Some(n) = transport.get(k).filter(|n| n.num().is_some()) {
                t.set(k, n.clone());
            }
        }
        for (i, k) in ["arrivalDelay", "departureDelay"].iter().enumerate() {
            let own = transport.get(k).and_then(V::num);
            // The game waits 2 seconds by itself.
            if let Some(ms) = own.or(Some(doors[i]).filter(|d| *d > 2000.0)) {
                t.set(k, V::Num(ms.floor()));
            }
        }
        if let Some(g) = group {
            t.set("groupFileName", V::Str(g));
        }
        new.set("transportVehicle", t);

        const KNOWN: &[&str] = &[
            "availability",
            "cost",
            "maintenance",
            "description",
            "emission",
            "railVehicle",
            "transportVehicle",
            "seatProvider",
            "cameraConfig",
            "particleSystem",
            "labelList",
            "cargoSlotProvider",
            "seats",
        ];
        if let V::Map(m) = &meta {
            for (k, x) in m {
                if !KNOWN.contains(&k.as_str()) && !x.is_empty() {
                    let what = format!("{} ({k})", v.name);
                    self.report.todo(
                        Fix::Details,
                        "Settings that TPF3 has no place for were left out",
                        &what,
                    );
                }
            }
        }

        let shows = |l: &V| {
            l.get("node")
                .is_some_and(|n| any_node(n, &|n| n.get("mesh").is_some()))
        };
        if !v.heading && !levels.iter().any(|(l, ..)| shows(l)) {
            self.report.todo(
                Fix::Parts,
                "Vehicles that came out empty: they were made of the old game's own parts, which aren't in the mod",
                &v.name,
            );
        }
        let (bounds, collider) = Self::box_around(&data);
        let model = V::map([
            ("boundingInfo", bounds),
            ("collider", collider),
            (
                "lods",
                V::List(levels.into_iter().map(|(l, ..)| l).collect()),
            ),
            ("metadata", new),
            ("version", V::Num(2.0)),
        ]);
        let path = self.names[&key(&v.file)].clone();
        self.files.push((path, model.to_file().into_bytes()));
        self.report.vehicles += usize::from(!v.heading);
    }

    /// The file each vehicle is listed under in the shop. Old mods often pointed at an
    /// empty model, or at the vehicle itself.
    pub fn groups(&self, picked: &[&Vehicle]) -> BTreeMap<String, String> {
        let mut members: BTreeMap<String, Vec<&Vehicle>> = BTreeMap::new();
        for v in picked {
            if let Some(g) = group_of(&v.data) {
                members.entry(g).or_default().push(v);
            }
        }
        let mut out = BTreeMap::new();
        for (head, members) in members {
            let head = if self.names.contains_key(&head) {
                head
            } else {
                key(&members[0].file)
            };
            for v in members {
                let k = key(&v.file);
                if k != head {
                    out.insert(k, self.names[&head].clone());
                }
            }
        }
        // The one at the top can't be under another.
        let heads: BTreeSet<String> = out.values().cloned().collect();
        out.retain(|k, _| !heads.contains(&self.names[k]));
        out
    }

    /// The train sets whose vehicles are all ported.
    pub fn train_sets(&mut self) {
        let m = self.m;
        let ready: Vec<_> = m
            .sets
            .iter()
            .filter(|s| !s.parts.is_empty() && s.parts.iter().all(|p| self.names.contains_key(p)))
            .collect();
        let mut names = BTreeMap::new();
        for s in &ready {
            let name = self.name("", &s.file, ".mu.lua");
            names.insert(key(&s.file), name);
            self.used.extend(
                m.source
                    .find(&format!("{}{}", super::look::UNITS, s.file))
                    .map(String::from),
            );
        }
        // Sets are grouped under one of them, by its full name.
        let group = |s: &super::look::TrainSet| {
            s.data
                .get("groupFileName")
                .and_then(V::text)
                .filter(|g| !g.is_empty())
                .map(key)
        };
        let mut heads: BTreeMap<String, String> = BTreeMap::new();
        for s in &ready {
            if let Some(g) = group(s) {
                let first = if names.contains_key(&g) {
                    g.clone()
                } else {
                    key(&s.file)
                };
                heads.entry(g).or_insert(first);
            }
        }
        for s in ready {
            let parts = s
                .data
                .get("vehicles")
                .map(V::list)
                .unwrap_or_default()
                .iter()
                .zip(&s.parts)
                .map(|(v, p)| {
                    V::map([
                        ("name", V::s(&self.names[p])),
                        (
                            "forward",
                            v.get("forward").cloned().unwrap_or(V::Bool(true)),
                        ),
                    ])
                })
                .collect();
            let k = key(&s.file);
            let mut name = self.text(s.data.get("name"));
            if name.is_empty() {
                name = V::s(&s.name);
            }
            let desc = self.text(s.data.get("desc"));
            let mut new = V::map([
                ("vehicles", V::List(parts)),
                ("name", name),
                ("desc", desc),
                ("filterTags", V::List(vec![V::s("default")])),
            ]);
            if let Some(h) = group(s).and_then(|g| heads.get(&g)).filter(|h| **h != k) {
                let head = names[h].trim_end_matches(".lua");
                let full = format!("{}::/{}/{head}", self.opt.mod_id, self.folder);
                new.set("groupFileName", V::Str(full));
            }
            self.files
                .push((names[&k].clone(), new.to_file().into_bytes()));
            self.report.sets += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain_and_keep_no_level() {
        assert_eq!(plain("Wagen (blau) Ä.X"), "wagen_blau_x");
        assert_eq!(plain("--"), "--");
        assert_eq!(plain("  "), "x");
        assert_eq!(node_name("Cube.001"), "Cube_001");
        for (old, new) in [
            ("open_1850_lod_2_body", "open_1850_body"),
            ("body_lod0", "body"),
            ("lod1", "lod1"),
            ("explode3", "explode3"),
            ("LOD_1_wheel", "wheel"),
            ("lod", "lod"),
        ] {
            assert_eq!(without_level(old), new);
        }
        let mut t = BTreeSet::new();
        assert_eq!(unique(&mut t, "a".into()), "a");
        assert_eq!(unique(&mut t, "a".into()), "a_2");
    }
}
