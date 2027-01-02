//! Gathering the parts of its textures that a model really uses onto one smaller
//! sheet, and moving the model's UVs to match.
//!
//! A spliced model keeps the materials of every model its pieces came from, so what
//! there is to paint is spread over several large textures, most of them unused.
//! [`Survey::of`] finds which areas are used, [`Survey::layout`] packs them, and
//! [`Survey::build`] makes the new textures, materials, meshes and `.mdl` text. What
//! was there before isn't changed, so other models that share it stay as they are.
//!
//! Areas are only moved (and, if asked, made smaller), never turned: tangents and
//! normal maps stay right. They move in steps of 8 pixels, so that a texture of half,
//! a quarter or an eighth of the size is copied pixel for pixel too.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use image::{Rgba as Px, RgbaImage};

use crate::lua::{Edits, Span};
use crate::material;
use crate::mdl::Mdl;
use crate::msh::{blob_path, RawAttr, RawMesh};
use crate::mtl::{type_needs_uv1, Mtl};
use crate::panwell::{free_name, short_stem};
use crate::parts::Change;
use crate::path::{reference_to, Resolved, Scope};
use crate::scene::{find_ref, ModelLocation};
use crate::texture::{self, all_levels, encode_dds, DdsKind};
use crate::workspace::Workspace;

/// Pixels (of the colour texture) in a step.
const CELL: u32 = 8;
/// Cells kept free round the first tile: one for the margin round each area, one for
/// UVs a hair outside.
const PAD: i64 = 2;
/// The largest texture made.
pub const LARGEST: u32 = 8192;
const SMALLEST: u32 = 64;
/// How far past a texture's edge a UV may be and still count as on it.
const HAIR: f64 = 1e-3;

/// What a texture is for. Textures of one kind are gathered on one sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Colour,
    MetalGlossAo,
    Normal,
    Cblend,
    CblendDirtRust,
}

impl Kind {
    fn of(map: &str) -> Option<Kind> {
        Some(match map {
            "map_albedo" | "map_albedo_opacity" => Kind::Colour,
            "map_metal_gloss_ao" => Kind::MetalGlossAo,
            "map_normal" => Kind::Normal,
            "map_cblend" => Kind::Cblend,
            "map_cblend_dirt_rust" => Kind::CblendDirtRust,
            _ => return None,
        })
    }

    /// The end of the new texture's name.
    pub fn suffix(self) -> &'static str {
        match self {
            Kind::Colour => "alb",
            Kind::MetalGlossAo => "mga",
            Kind::Normal => "nrm",
            Kind::Cblend => "cblend",
            Kind::CblendDirtRust => "cblend_dirt_rust",
        }
    }

    /// What goes where nothing is used.
    fn blank(self) -> [u8; 4] {
        match self {
            Kind::Colour => [150, 150, 150, 0],
            Kind::MetalGlossAo => [0, 90, 255, 255],
            Kind::Normal => [128, 128, 255, 255],
            Kind::Cblend | Kind::CblendDirtRust => [0, 0, 0, 255],
        }
    }
}

/// Textures that belong together: one colour texture and the others laid out like it.
#[derive(Debug, Clone)]
pub struct Source {
    pub maps: BTreeMap<Kind, PathBuf>,
    /// Size of the colour texture.
    pub size: [u32; 2],
    /// Names of the materials that use it.
    pub materials: Vec<String>,
    /// How much of the colour texture is used, 0 to 1.
    pub used: f64,
    /// It looks like a decal or nameplate that was laid onto the model as a picture of
    /// its own.
    pub decal: bool,
    clamp: bool,
    /// The colour texture has no meaning in its alpha.
    opaque: bool,
    grid: Grid,
}

/// Which cells of a texture are used, and the area each belongs to.
#[derive(Debug, Clone, Default)]
struct Grid {
    w: usize,
    h: usize,
    /// Before areas are made: 1 for used. Afterwards the area's number plus 1.
    cells: Vec<u32>,
    areas: Vec<Area>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

struct Material {
    file: PathBuf,
    name: String,
    at: Resolved,
    text: String,
    maps: BTreeMap<Kind, PathBuf>,
    clamp: bool,
    opaque: bool,
    source: usize,
}

/// One mesh with one set of materials, as some nodes draw it.
struct Draw {
    file: PathBuf,
    raw: Arc<RawMesh>,
    /// For each sub-mesh, the material to gather, if it can be.
    takes: Vec<Option<usize>>,
    /// Where it is written in the model, and its materials.
    mesh_spans: Vec<Span>,
    material_spans: Vec<Vec<Span>>,
}

/// Something that keeps the textures it has.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LeftOut {
    pub what: String,
    pub why: String,
}

/// What a model uses of its textures.
pub struct Survey {
    pub file: PathBuf,
    pub sources: Vec<Source>,
    pub left_out: Vec<LeftOut>,
    /// Mods (by id) and the game, where the textures aren't the open mod's own.
    pub borrowed: BTreeSet<String>,
    at: Resolved,
    mdl: Mdl,
    materials: Vec<Material>,
    draws: Vec<Draw>,
    images: Mutex<HashMap<PathBuf, Arc<RgbaImage>>>,
}

/// Where every area goes on the new sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub size: [u32; 2],
    /// 1 keeps every pixel; below that the areas are made smaller.
    pub scale: f64,
    /// Share of the sheet that is used, 0 to 1.
    pub filled: f64,
    /// For each source that is gathered, each area's place in cells.
    places: BTreeMap<usize, Vec<[u32; 2]>>,
}

/// A file to write, if there is anything to put in it.
type NewFile = Option<(PathBuf, Vec<u8>)>;

/// What [`pack_any`] sorts by, largest first.
type Order = fn(&Shape) -> (u64, u64);

/// A triangle's UVs moved by whole tiles to where the texture is. `None` if it is too
/// large for that, or is off the edge of a texture that doesn't repeat.
fn fold(t: [[f64; 2]; 3], clamp: bool) -> Option<[[f64; 2]; 3]> {
    let mut out = t;
    for k in 0..2 {
        let lo = t.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min);
        let hi = t.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max);
        if !lo.is_finite() || !hi.is_finite() {
            return None;
        }
        if clamp {
            if lo < -HAIR || hi > 1.0 + HAIR {
                return None;
            }
            continue;
        }
        if hi - lo > 1.0 + 2.0 * HAIR {
            return None;
        }
        let tile = (lo + HAIR).floor();
        out.iter_mut().for_each(|p| p[k] -= tile);
    }
    Some(out)
}

impl Grid {
    fn new(size: [u32; 2]) -> Grid {
        let side = |n: u32| ((2 * n).div_ceil(CELL) as i64 + 2 * PAD) as usize;
        let (w, h) = (side(size[0]), side(size[1]));
        Grid {
            w,
            h,
            cells: vec![0; w * h],
            areas: vec![],
        }
    }

    /// A UV as a place in cells.
    fn spot(size: [u32; 2], uv: [f64; 2]) -> [f64; 2] {
        [0, 1].map(|k| uv[k] * size[k] as f64 / CELL as f64 + PAD as f64)
    }

    fn index(&self, p: [f64; 2]) -> usize {
        let x = (p[0].floor().max(0.0) as usize).min(self.w - 1);
        let y = (p[1].floor().max(0.0) as usize).min(self.h - 1);
        y * self.w + x
    }

    /// Mark every cell a triangle touches.
    fn mark(&mut self, t: [[f64; 2]; 3]) {
        let range = |k: usize, most: usize| {
            let lo = t.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min);
            let hi = t.iter().map(|p| p[k]).fold(0.0, f64::max);
            (lo.floor().max(0.0) as usize)..=(hi.floor() as usize).min(most - 1)
        };
        let edges = [0, 1, 2].map(|i| {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            // The edge's normal, and which side the third corner is on.
            let n = [a[1] - b[1], b[0] - a[0]];
            let side = |p: [f64; 2]| n[0] * (p[0] - a[0]) + n[1] * (p[1] - a[1]);
            let far = side(t[(i + 2) % 3]);
            (a, n, far.min(0.0), far.max(0.0))
        });
        for y in range(1, self.h) {
            for x in range(0, self.w) {
                let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
                let touches = edges.iter().all(|(a, n, lo, hi)| {
                    let d = n[0] * (cx - a[0]) + n[1] * (cy - a[1]);
                    let r = (n[0].abs() + n[1].abs()) * 0.5 + 1e-9;
                    d + r >= *lo && d - r <= *hi
                });
                if touches {
                    self.cells[y * self.w + x] = 1;
                }
            }
        }
        for p in t {
            let i = self.index(p);
            self.cells[i] = 1;
        }
    }

    /// Whether a cell is in an area or its margin of one cell. Margins may overlap: what
    /// is in two of them is copied twice.
    fn holds(&self, area: usize, x: usize, y: usize) -> bool {
        (y.saturating_sub(1)..=(y + 1).min(self.h - 1)).any(|y| {
            let row = &self.cells[y * self.w..][x.saturating_sub(1)..=(x + 1).min(self.w - 1)];
            row.contains(&(area as u32 + 1))
        })
    }

    /// Find the areas of used cells that hang together. Returns how many cells they cover.
    fn find_areas(&mut self) -> usize {
        let (w, h) = (self.w, self.h);
        let wide = std::mem::take(&mut self.cells);
        // Flood each area with its number.
        let mut boxes: Vec<[usize; 4]> = Vec::new();
        let mut label = vec![0u32; w * h];
        let mut covered = 0;
        let mut todo = Vec::new();
        for start in 0..w * h {
            if wide[start] == 0 || label[start] != 0 {
                continue;
            }
            let id = boxes.len() as u32 + 1;
            let mut b = [usize::MAX, usize::MAX, 0, 0];
            label[start] = id;
            todo.push(start);
            while let Some(i) = todo.pop() {
                let (x, y) = (i % w, i / w);
                covered += 1;
                b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
                for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        let n = ny * w + nx;
                        if wide[n] != 0 && label[n] == 0 {
                            label[n] = id;
                            todo.push(n);
                        }
                    }
                }
            }
            boxes.push(b);
        }
        // What lies inside another area's box, such as in its window openings, travels
        // with it: it takes no more room, and what was side by side stays so.
        let mut into: Vec<usize> = (0..boxes.len()).collect();
        let mut live: Vec<usize> = (0..boxes.len()).collect();
        let mut changed = true;
        while changed {
            changed = false;
            let mut i = 0;
            while i < live.len() {
                let mut j = i + 1;
                while j < live.len() {
                    let (a, b) = (boxes[live[i]], boxes[live[j]]);
                    let both = [
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        a[2].max(b[2]),
                        a[3].max(b[3]),
                    ];
                    if both == a || both == b {
                        boxes[live[i]] = both;
                        into[live[j]] = live[i];
                        live.swap_remove(j);
                        changed = true;
                    } else {
                        j += 1;
                    }
                }
                i += 1;
            }
        }
        let number: HashMap<usize, u32> = (live.iter().enumerate())
            .map(|(n, b)| (*b, n as u32 + 1))
            .collect();
        let end = |mut i: usize| {
            while into[i] != i {
                i = into[i];
            }
            number[&i]
        };
        let of: Vec<u32> = (0..boxes.len()).map(end).collect();
        for l in label.iter_mut().filter(|l| **l != 0) {
            *l = of[*l as usize - 1];
        }
        self.cells = label;
        // With the margin round them.
        self.areas = live
            .iter()
            .map(|i| {
                let b = boxes[*i];
                let b = [
                    b[0].saturating_sub(1),
                    b[1].saturating_sub(1),
                    (b[2] + 1).min(w),
                    (b[3] + 1).min(h),
                ]
                .map(|v| v as u32);
                Area {
                    x: b[0],
                    y: b[1],
                    w: b[2] - b[0],
                    h: b[3] - b[1],
                }
            })
            .collect();
        covered
    }
}

/// Whether a material can take its textures from another sheet, and which it has.
fn read_material(
    ws: &Workspace,
    from: &ModelLocation,
    written: &str,
) -> Result<Material, (String, String)> {
    let name = written.rsplit('/').next().unwrap_or(written);
    let name = name.strip_suffix(".mtl").unwrap_or(name).to_string();
    let no = |why: &str| (name.clone(), why.to_string());
    let file = find_ref(ws, &from.file, from.at.as_ref(), written).map_err(|e| no(&e))?;
    let at = ws
        .resolve_file(&file)
        .ok_or_else(|| no("it's in no mod that is known"))?;
    let text = std::fs::read_to_string(&file).map_err(|e| no(&e.to_string()))?;
    let m = Mtl::parse(text.clone()).map_err(|e| no(&e.to_string()))?;
    let kind = m.material_type().unwrap_or_default().to_string();
    if !kind.contains("PHYS") {
        return Err(no("it glows or is of a special kind"));
    }
    if kind.contains("LIGHT") {
        return Err(no("its windows light up, and their masks aren't moved yet"));
    }
    if let Some(v) = material::numbers(&m, "tex_animation", "uvSpeed") {
        if v.iter().any(|v| *v != 0.0) {
            return Err(no("its texture moves"));
        }
    }
    if material::value(&m, "tex_animation", "frameSize").is_some() {
        return Err(no("its texture moves"));
    }
    let mut maps = BTreeMap::new();
    let mut opaque = false;
    for t in m.textures() {
        if t.sampler.is_empty() {
            return Err(no("it's written the way TPF2 did; port it first"));
        }
        let Some(k) = Kind::of(&t.map) else {
            match t.map.as_str() {
                "map_dirt" | "map_rust" | "map_dirt_normal" | "map_rust_normal" => continue,
                "map_ao" if type_needs_uv1(&kind) => continue,
                "map_op_1" | "map_op_2" => {
                    return Err(no("it has an overlay, which is laid out by the same UVs"))
                }
                other => return Err(no(&format!("it has a texture of another kind ({other})"))),
            }
        };
        opaque |= t.map == "map_albedo";
        let path =
            find_ref(ws, &file, Some(&at), &t.path).map_err(|e| no(&format!("texture {e}")))?;
        maps.insert(k, std::fs::canonicalize(&path).unwrap_or(path));
    }
    if !maps.contains_key(&Kind::Colour) {
        return Err(no("it has no colour texture"));
    }
    let wraps = ["map_albedo", "map_albedo_opacity"]
        .iter()
        .flat_map(|map| ["wrapS", "wrapT"].map(|k| material::texture_option(&m, map, k)))
        .flatten()
        .collect::<Vec<_>>();
    if wraps.iter().any(|w| w.contains("MIRROR")) {
        return Err(no("its texture repeats mirrored"));
    }
    Ok(Material {
        clamp: wraps.iter().any(|w| w.contains("CLAMP")),
        file,
        name,
        at,
        text,
        maps,
        opaque,
        source: 0,
    })
}

/// The size of a picture, from as little of the file as will do.
fn size_of(path: &Path) -> Result<[u32; 2], String> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(128).read_to_end(&mut head))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some((w, h, _)) = texture::dds_levels(&head).filter(|(w, h, _)| *w > 0 && *h > 0) {
        return Ok([w, h]);
    }
    let (img, _) = texture::load(path)?;
    Ok([img.width, img.height])
}

/// The UVs of a sub-mesh's triangles.
fn triangles(raw: &RawMesh, sub: usize) -> Option<Vec<[[f64; 2]; 3]>> {
    let uv = raw.attr("uv0").filter(|a| a.num_comp == 2)?;
    let list = raw.submeshes[sub].get("uv0")?;
    let at = |i: u32| [0, 1].map(|k| uv.data[i as usize * 2 + k] as f64);
    Some(list.as_chunks::<3>().0.iter().map(|t| t.map(at)).collect())
}

impl Survey {
    /// Look at everything `file` draws, in every LOD.
    pub fn of(ws: &Workspace, file: &Path) -> Result<Survey, String> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let mdl = Mdl::parse(text).map_err(|e| format!("{}: {e}", file.display()))?;
        let loc = ModelLocation::find(ws, file);
        let at = (loc.at.clone())
            .filter(|a| ws.is_current(&a.scope))
            .ok_or("this model isn't inside a mod's content folder")?;
        let at = Resolved {
            scope: Scope::Current,
            content_path: at.content_path,
        };

        let mut left: BTreeSet<LeftOut> = BTreeSet::new();
        let mut materials: Vec<Material> = Vec::new();
        let mut known: HashMap<String, Option<usize>> = HashMap::new();
        let mut meshes: HashMap<PathBuf, Option<Arc<RawMesh>>> = HashMap::new();
        let mut draws: Vec<Draw> = Vec::new();
        let mut same: HashMap<(PathBuf, Vec<Option<usize>>), usize> = HashMap::new();

        // Every mesh as it is drawn, with where it and its materials are written.
        let mut written = Vec::new();
        mdl.walk(|_, _, node| {
            for (mesh, mats) in [("mesh", "materials"), ("skin", "skinMaterials")] {
                let Some(m) = node.get(mesh) else { continue };
                let Some(s) = m.as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                let mats: Vec<(String, Span)> = (node.get_table(mats).into_iter())
                    .flat_map(|t| t.array())
                    .map(|n| (n.as_str().unwrap_or("").to_string(), n.span))
                    .collect();
                written.push((s.to_string(), m.span, mats));
            }
        });
        for (mesh, span, mats) in written {
            let path = match find_ref(ws, file, loc.at.as_ref(), &mesh) {
                Ok(p) => p,
                Err(why) => {
                    left.insert(LeftOut { what: mesh, why });
                    continue;
                }
            };
            let name = crate::parts::leaf(&mesh).to_string();
            let raw = meshes.entry(path.clone()).or_insert_with(|| {
                let read = || {
                    let src = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                    let blob = std::fs::read(blob_path(&path.to_string_lossy()))
                        .map_err(|e| e.to_string())?;
                    RawMesh::read(&src, &blob)
                };
                read()
                    .map_err(|why| {
                        left.insert(LeftOut {
                            what: name.clone(),
                            why,
                        })
                    })
                    .ok()
                    .map(Arc::new)
            });
            let Some(raw) = raw.clone() else { continue };
            let takes: Vec<Option<usize>> = (0..raw.submeshes.len())
                .map(|i| {
                    let (written, _) = mats.get(i).filter(|m| !m.0.is_empty())?;
                    *known.entry(written.clone()).or_insert_with(|| {
                        match read_material(ws, &loc, written) {
                            Ok(m) => {
                                let have = materials.iter().position(|x| x.file == m.file);
                                Some(have.unwrap_or_else(|| {
                                    materials.push(m);
                                    materials.len() - 1
                                }))
                            }
                            Err((what, why)) => {
                                left.insert(LeftOut { what, why });
                                None
                            }
                        }
                    })
                })
                .collect();
            let spans: Vec<Span> = mats.iter().map(|m| m.1).collect();
            let i = *same
                .entry((path.clone(), takes.clone()))
                .or_insert_with(|| {
                    draws.push(Draw {
                        file: path,
                        raw,
                        takes,
                        mesh_spans: vec![],
                        material_spans: vec![],
                    });
                    draws.len() - 1
                });
            draws[i].mesh_spans.push(span);
            draws[i].material_spans.push(spans);
        }

        // Parts whose texture repeats across a single triangle can't be gathered.
        for d in &mut draws {
            for i in 0..d.takes.len() {
                let Some(m) = d.takes[i] else { continue };
                let m = &materials[m];
                let why = match triangles(&d.raw, i) {
                    None => "has no UVs",
                    Some(t) if t.iter().any(|t| fold(*t, m.clamp).is_none()) => {
                        "its texture repeats across it"
                    }
                    Some(_) => continue,
                };
                let mesh = d.file.file_stem().unwrap_or_default().to_string_lossy();
                left.insert(LeftOut {
                    what: format!("{mesh} ({})", m.name),
                    why: why.into(),
                });
                d.takes[i] = None;
            }
        }

        let sources = group(&mut materials, &draws)?;
        let borrowed = (materials.iter())
            .filter(|m| {
                draws.iter().any(|d| {
                    d.takes
                        .iter()
                        .flatten()
                        .any(|t| materials[*t].file == m.file)
                })
            })
            .flat_map(|m| m.maps.values())
            .filter_map(|p| match ws.resolve_file(p)?.scope {
                Scope::Current => None,
                Scope::Mod(id) => (!ws.is_current(&Scope::Mod(id.clone()))).then_some(id),
                Scope::BaseGame => Some("the base game".to_string()),
            })
            .collect();
        Ok(Survey {
            file: file.to_path_buf(),
            sources,
            left_out: left.into_iter().collect(),
            borrowed,
            at,
            mdl,
            materials,
            draws,
            images: Mutex::default(),
        })
    }

    /// Place the areas of the picked sources on one sheet. Without a `size` it is the
    /// smallest that keeps every pixel; with one, the areas are made smaller to fit if
    /// they must.
    pub fn layout(&self, picked: &[bool], size: Option<[u32; 2]>) -> Result<Layout, String> {
        let mut all: Vec<(usize, usize, Area)> = Vec::new();
        for (si, s) in self.sources.iter().enumerate() {
            if picked.get(si) == Some(&true) {
                all.extend(s.grid.areas.iter().enumerate().map(|(i, a)| (si, i, *a)));
            }
        }
        if all.is_empty() {
            return Err("nothing is ticked".into());
        }
        let shapes = |scale: f64| -> Vec<Shape> {
            all.iter()
                .map(|(si, i, a)| Shape::of(&self.sources[*si].grid, *i, a, scale))
                .collect()
        };
        let room = |shapes: &[Shape]| shapes.iter().map(|s| s.cells).sum::<u64>();
        let full = shapes(1.0);
        let fit = |size: [u32; 2], shapes: &[Shape]| {
            let sheet = size.map(|n| n / CELL);
            (room(shapes) <= sheet[0] as u64 * sheet[1] as u64)
                .then(|| pack_any(shapes, sheet))
                .flatten()
        };
        let whole = || {
            let need = room(&full) * (CELL * CELL) as u64;
            sizes()
                .into_iter()
                .filter(|s| s[0] as u64 * s[1] as u64 >= need)
                .find_map(|s| Some((s, 1.0, fit(s, &full)?)))
        };
        let squeeze = |size: [u32; 2]| {
            if let Some(p) = fit(size, &full) {
                return Some((size, 1.0, p));
            }
            let (mut lo, mut hi, mut best) = (0.0, 1.0, None);
            for _ in 0..7 {
                let mid = (lo + hi) / 2.0;
                match fit(size, &shapes(mid)) {
                    Some(p) => (lo, best) = (mid, Some((size, mid, p))),
                    None => hi = mid,
                }
            }
            best
        };
        let (size, scale, places) = match size {
            Some(s) => squeeze(s),
            None => whole().or_else(|| squeeze([LARGEST; 2])),
        }
        .ok_or("there are too many separate areas for a sheet of this size")?;
        let mut by_source: BTreeMap<usize, Vec<[u32; 2]>> = BTreeMap::new();
        for (si, s) in self.sources.iter().enumerate() {
            if picked.get(si) == Some(&true) {
                by_source.insert(si, vec![[0; 2]; s.grid.areas.len()]);
            }
        }
        let filled =
            room(&shapes(scale)) as f64 * (CELL * CELL) as f64 / (size[0] as f64 * size[1] as f64);
        for ((si, i, _), p) in all.iter().zip(places) {
            by_source.get_mut(si).expect("it was picked")[*i] = p;
        }
        Ok(Layout {
            size,
            scale,
            filled,
            places: by_source,
        })
    }

    fn image(&self, path: &Path) -> Result<Arc<RgbaImage>, String> {
        if let Some(i) = self.images.lock().unwrap().get(path) {
            return Ok(i.clone());
        }
        let (img, _) = texture::load(path)?;
        let img = RgbaImage::from_raw(img.width, img.height, img.pixels)
            .ok_or_else(|| format!("{} is cut short", path.display()))?;
        let img = Arc::new(img);
        (self.images.lock().unwrap()).insert(path.to_path_buf(), img.clone());
        Ok(img)
    }

    /// The new sheet of one kind, `part` of the layout's size (1 is all of it).
    /// `None` if nothing picked has such a texture. Also says whether its alpha is used.
    fn sheet(
        &self,
        l: &Layout,
        kind: Kind,
        part: f64,
    ) -> Result<Option<(RgbaImage, bool)>, String> {
        let (w, h) = (
            ((l.size[0] as f64 * part).round() as u32).max(1),
            ((l.size[1] as f64 * part).round() as u32).max(1),
        );
        let mut out = RgbaImage::from_pixel(w, h, Px(kind.blank()));
        let (mut any, mut alpha) = (false, false);
        for (si, places) in &l.places {
            let s = &self.sources[*si];
            let Some(path) = s.maps.get(&kind) else {
                continue;
            };
            let img = self.image(path)?;
            any = true;
            let opaque = kind == Kind::Colour && s.opaque;
            // Pixels of this texture to one of the sheet's.
            let step = [0, 1].map(|k| {
                let side = [img.width(), img.height()][k] as f64;
                side / s.size[k] as f64 / (part * l.scale)
            });
            for (ai, (a, p)) in s.grid.areas.iter().zip(places).enumerate() {
                let from = [
                    (a.x as i64 - PAD) * CELL as i64,
                    (a.y as i64 - PAD) * CELL as i64,
                ];
                let edge = |cell: u32, n: u32, most: u32| {
                    let lo = (cell * CELL) as f64 * part;
                    let hi = lo + (n * CELL) as f64 * l.scale * part;
                    (lo.floor() as u32)..(hi.ceil() as u32).min(most)
                };
                for y in edge(p[1], a.h, h) {
                    for x in edge(p[0], a.w, w) {
                        // The same spot on the old colour texture, in its pixels.
                        let q = [0, 1].map(|k| {
                            let on = ([x, y][k] as f64 + 0.5) / part - (p[k] * CELL) as f64;
                            from[k] as f64 + on / l.scale
                        });
                        let cell = [0, 1].map(|k| q[k] / CELL as f64 + PAD as f64);
                        let i = s.grid.index(cell);
                        if !s.grid.holds(ai, i % s.grid.w, i / s.grid.w) {
                            continue;
                        }
                        let uv = [0, 1].map(|k| q[k] / s.size[k] as f64);
                        let mut c = sample(&img, uv, step, s.clamp);
                        if opaque {
                            c[3] = 255;
                        }
                        alpha |= c[3] < 250;
                        out.put_pixel(x, y, Px(c));
                    }
                }
            }
        }
        Ok(any.then_some((out, alpha)))
    }

    /// What the new colour texture will look like, at most `side` pixels wide and high.
    pub fn preview(&self, l: &Layout, side: u32) -> Result<RgbaImage, String> {
        let part = (side as f64 / l.size[0].max(l.size[1]) as f64).min(1.0);
        Ok(self
            .sheet(l, Kind::Colour, part)?
            .map(|s| s.0)
            .unwrap_or_default())
    }

    /// A source's colour texture as it is, with what the model doesn't use darkened.
    pub fn preview_source(&self, source: usize, side: u32) -> Result<RgbaImage, String> {
        let s = &self.sources[source];
        let img = self.image(&s.maps[&Kind::Colour])?;
        let part = (side as f64 / s.size[0].max(s.size[1]) as f64).min(1.0);
        let n = s.size.map(|n| ((n as f64 * part) as u32).max(1));
        let step = [0, 1].map(|k| s.size[k] as f64 / n[k] as f64);
        Ok(RgbaImage::from_fn(n[0], n[1], |x, y| {
            let uv = [
                (x as f64 + 0.5) / n[0] as f64,
                (y as f64 + 0.5) / n[1] as f64,
            ];
            let c = sample(&img, uv, step, true);
            let used = [0.0, 1.0].iter().any(|dx| {
                [0.0, 1.0].iter().any(|dy| {
                    let p = Grid::spot(s.size, [uv[0] + dx, uv[1] + dy]);
                    s.grid.cells[s.grid.index(p)] != 0
                })
            });
            // Shown solid: see-through paint would hide what is there.
            let k = if used { 4 } else { 1 };
            let [r, g, b] = [c[0], c[1], c[2]].map(|v| (v as u16 * k / 4) as u8);
            Px([r, g, b, 255])
        }))
    }

    /// How large the kind's sheet is next to the colour sheet: as sharp as the sharpest
    /// texture that goes on it, by halves.
    fn part_of(&self, l: &Layout, kind: Kind) -> f64 {
        let sharpest = (l.places.keys())
            .filter_map(|si| {
                let s = &self.sources[*si];
                let size = size_of(s.maps.get(&kind)?).ok()?;
                Some(size[0] as f64 / s.size[0] as f64)
            })
            .fold(0.0, f64::max);
        let most = LARGEST as f64 / l.size[0].max(l.size[1]) as f64;
        // Not below 4 pixels, the smallest a compressed texture has.
        let least = 4.0 / l.size[0].min(l.size[1]) as f64;
        2f64.powf(sharpest.max(1e-6).log2().ceil())
            .min(most)
            .clamp(least.min(1.0), 2.0)
    }

    /// Make every file. Nothing is written until the change is committed. The second
    /// part is where the new colour texture will be.
    pub fn build(&self, l: &Layout) -> Result<(Change, PathBuf), String> {
        let dir = self.file.parent().ok_or("the model has no folder")?;
        let stem = short_stem(&self.file.file_stem().unwrap_or_default().to_string_lossy());
        let mut mats: BTreeSet<usize> = BTreeSet::new();
        for m in self.draws.iter().flat_map(|d| d.takes.iter().flatten()) {
            if l.places.contains_key(&self.materials[*m].source) {
                mats.insert(*m);
            }
        }
        // Two materials of one name can come from two mods.
        let mut taken = BTreeSet::new();
        let names: BTreeMap<usize, String> = (mats.iter())
            .map(|m| {
                let base = short_stem(&self.materials[*m].name);
                let name = (1..)
                    .map(|i| {
                        if i == 1 {
                            base.clone()
                        } else {
                            format!("{base}_{i}")
                        }
                    })
                    .find(|n| !taken.contains(n))
                    .expect("some number is free");
                taken.insert(name.clone());
                (*m, name)
            })
            .collect();
        let tex = |n: usize, k: Kind| format!("tex/{stem}_u{n}_{}.dds", k.suffix());
        let mat = |n: usize, m: usize| format!("mat/{stem}_u{n}_{}.mtl", names[&m]);
        let msh = |n: usize, i: usize| format!("msh/{stem}_u{n}_{i}.msh");
        let n = free_name(dir, |n| {
            let mut all = vec![format!("mat/{}", tex(n, Kind::Colour))];
            all.extend(mats.iter().map(|m| mat(n, *m)));
            all.extend((0..self.draws.len()).map(|i| msh(n, i)));
            all
        });
        let folder = match self.at.content_path.rsplit_once('/') {
            Some((d, _)) => format!("{d}/"),
            None => String::new(),
        };
        let content = |rel: &str| Resolved {
            scope: Scope::Current,
            content_path: format!("{folder}{rel}"),
        };

        let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        let kinds: BTreeSet<Kind> = (l.places.keys())
            .flat_map(|s| self.sources[*s].maps.keys().copied())
            .collect();
        let made: Vec<Result<NewFile, String>> = std::thread::scope(|sc| {
            let jobs: Vec<_> = kinds
                .iter()
                .map(|&k| {
                    let to = dir.join("mat").join(tex(n, k));
                    sc.spawn(move || {
                        let part = self.part_of(l, k);
                        let Some((img, alpha)) = self.sheet(l, k, part)? else {
                            return Ok(None);
                        };
                        let kind = match k {
                            Kind::Normal => DdsKind::Bc5,
                            _ if alpha => DdsKind::Bc3,
                            _ => DdsKind::Bc1,
                        };
                        Ok(Some((to, encode_dds(&all_levels(img), kind))))
                    })
                })
                .collect();
            (jobs.into_iter())
                .map(|j| {
                    j.join()
                        .unwrap_or_else(|_| Err("making a texture failed".into()))
                })
                .collect()
        });
        for m in made {
            files.extend(m?);
        }

        for m in &mats {
            let at = content(&mat(n, *m));
            files.push((
                dir.join(mat(n, *m)),
                self.material_text(&self.materials[*m], &at, |k| tex(n, k))?
                    .into_bytes(),
            ));
        }

        let mut e = Edits::new();
        let mut made = 0;
        for (i, d) in self.draws.iter().enumerate() {
            let moves =
                |m: &Option<usize>| m.filter(|m| l.places.contains_key(&self.materials[*m].source));
            if d.takes.iter().all(|m| moves(m).is_none()) {
                continue;
            }
            let (text, blob) = self.moved(d, l, &moves)?.write();
            let rel = msh(n, i);
            files.push((dir.join(blob_path(&rel)), blob));
            files.push((dir.join(&rel), text.into_bytes()));
            made += 1;
            let mesh = reference_to(&self.at, &content(&rel));
            for s in &d.mesh_spans {
                e.replace_string(*s, &mesh);
            }
            for spans in &d.material_spans {
                for (m, s) in d.takes.iter().zip(spans) {
                    if let Some(m) = moves(m) {
                        e.replace_string(*s, &reference_to(&self.at, &content(&mat(n, m))));
                    }
                }
            }
        }
        let text = e.apply(&self.mdl.file.src).map_err(|e| e.to_string())?;
        let colour = dir.join("mat").join(tex(n, Kind::Colour));
        Ok((
            Change {
                text,
                files,
                what: format!(
                    "Gathered {} on one of {} × {} ({made} meshes)",
                    match l.places.len() {
                        1 => "1 texture".to_string(),
                        n => format!("{n} textures"),
                    },
                    l.size[0],
                    l.size[1]
                ),
                ..Default::default()
            },
            colour,
        ))
    }

    /// Write a change made by [`Survey::build`].
    pub fn commit(
        &self,
        change: Change,
        backup_dir: &Path,
        protected: Vec<PathBuf>,
    ) -> Result<crate::fileops::Done, String> {
        change.commit(&self.file, &self.mdl.file.src, backup_dir, protected)
    }

    fn material_text(
        &self,
        m: &Material,
        at: &Resolved,
        tex: impl Fn(Kind) -> String,
    ) -> Result<String, String> {
        let text = material::text_for_copy(&m.text, &m.at, at)?;
        let text = (Mtl::parse(text).map_err(|e| e.to_string())?)
            .rewrite_textures(|t| Kind::of(&t.map).map(&tex))
            .map_err(|e| e.to_string())?;
        // The new one keeps two channels, whatever the old ones did.
        material::set_texture_option(&text, "map_normal", "redGreen", Some("true"))
    }

    /// A mesh with the UVs of its gathered parts moved.
    fn moved(
        &self,
        d: &Draw,
        l: &Layout,
        moves: &impl Fn(&Option<usize>) -> Option<usize>,
    ) -> Result<RawMesh, String> {
        let mut raw = (*d.raw).clone();
        let mut uvs = RawAttr::new("uv0", 2);
        let mut seen: HashMap<[u32; 2], u32> = HashMap::new();
        let mut put =
            |uv: [f32; 2]| *(seen.entry(uv.map(f32::to_bits))).or_insert_with(|| uvs.push(&uv));
        for (i, m) in d.takes.iter().enumerate() {
            let Some(old) = triangles(&d.raw, i) else {
                // Without UVs there is nothing to keep either.
                continue;
            };
            let new: Vec<u32> = match moves(m) {
                None => (old.iter().flatten())
                    .map(|uv| put(uv.map(|v| v as f32)))
                    .collect(),
                Some(m) => {
                    let m = &self.materials[m];
                    let s = &self.sources[m.source];
                    let places = &l.places[&m.source];
                    let mut out = Vec::with_capacity(old.len() * 3);
                    for t in old {
                        let t = fold(t, m.clamp).ok_or("a texture repeats across a part")?;
                        let id = s.grid.cells[s.grid.index(Grid::spot(s.size, t[0]))];
                        let (a, p) = (id as usize)
                            .checked_sub(1)
                            .map(|i| (s.grid.areas[i], places[i]))
                            .ok_or("a part isn't in any area")?;
                        for uv in t {
                            out.push(put([0, 1].map(|k| {
                                let from = ([a.x, a.y][k] as i64 - PAD) * CELL as i64;
                                let px = uv[k] * s.size[k] as f64 - from as f64;
                                let on = (p[k] * CELL) as f64 + px * l.scale;
                                (on / l.size[k] as f64) as f32
                            })));
                        }
                    }
                    out
                }
            };
            *(raw.submeshes[i].get_mut("uv0")).expect("it was just read") = new;
        }
        *raw.attr_mut("uv0").ok_or("the mesh has no UVs")? = uvs;
        raw.check()?;
        Ok(raw)
    }
}

/// Put the materials that share a colour texture together, and mark what is used.
fn group(materials: &mut [Material], draws: &[Draw]) -> Result<Vec<Source>, String> {
    let used: BTreeSet<usize> = draws
        .iter()
        .flat_map(|d| d.takes.iter().flatten().copied())
        .collect();
    let mut sources: Vec<Source> = Vec::new();
    for i in used {
        let m = &mut materials[i];
        let fits = |s: &Source| {
            s.maps.get(&Kind::Colour) == m.maps.get(&Kind::Colour)
                && s.opaque == m.opaque
                && (s.maps.iter()).all(|(k, p)| m.maps.get(k).is_none_or(|q| p == q))
        };
        let si = match sources.iter().position(fits) {
            Some(si) => si,
            None => {
                let size = size_of(&m.maps[&Kind::Colour])?;
                sources.push(Source {
                    maps: BTreeMap::new(),
                    size,
                    materials: vec![],
                    used: 0.0,
                    decal: true,
                    clamp: true,
                    opaque: m.opaque,
                    grid: Grid::new(size),
                });
                sources.len() - 1
            }
        };
        let s = &mut sources[si];
        s.maps.extend(m.maps.clone());
        s.clamp &= m.clamp;
        // The names MCE's Decals panel gives.
        s.decal &= m.name.starts_with("decal_") || m.name.contains("nameplate");
        s.materials.push(m.name.clone());
        m.source = si;
    }
    for d in draws {
        for (i, m) in d.takes.iter().enumerate() {
            let Some(m) = m else { continue };
            let m = &materials[*m];
            let s = &mut sources[m.source];
            for t in triangles(&d.raw, i).into_iter().flatten() {
                let t = fold(t, m.clamp).ok_or("a texture repeats across a part")?;
                s.grid.mark(t.map(|uv| Grid::spot(s.size, uv)));
            }
        }
    }
    for s in &mut sources {
        let covered = s.grid.find_areas();
        let all = s.size[0].div_ceil(CELL) as f64 * s.size[1].div_ceil(CELL) as f64;
        s.used = (covered as f64 / all).min(1.0);
    }
    // The ones with the most on them first.
    let on = |s: &Source| s.used * s.size[0] as f64 * s.size[1] as f64;
    let mut order: Vec<usize> = (0..sources.len()).collect();
    order.sort_by(|a, b| on(&sources[*b]).total_cmp(&on(&sources[*a])));
    for m in materials {
        m.source = order.iter().position(|i| *i == m.source).unwrap_or(0);
    }
    Ok(order.into_iter().map(|i| sources[i].clone()).collect())
}

/// Sheet sizes from small to large, squares before oblongs of about their size.
pub fn sizes() -> Vec<[u32; 2]> {
    let mut out = Vec::new();
    let mut n = SMALLEST;
    while n <= LARGEST {
        out.push([n, n]);
        if n < LARGEST {
            out.push([n * 2, n]);
            out.push([n, n * 2]);
        }
        n *= 2;
    }
    out
}

/// The cells an area takes on the sheet, a bit for each, by row.
struct Shape {
    w: u32,
    h: u32,
    rows: Vec<Vec<u64>>,
    cells: u64,
}

impl Shape {
    fn of(grid: &Grid, area: usize, a: &Area, scale: f64) -> Shape {
        let side = |n: u32| ((n as f64 * scale - 1e-9).ceil() as u32).max(1);
        let (w, h) = (side(a.w), side(a.h));
        let mut rows = vec![vec![0u64; w.div_ceil(64) as usize]; h as usize];
        for y in 0..a.h {
            for x in 0..a.w {
                if !grid.holds(area, (a.x + x) as usize, (a.y + y) as usize) {
                    continue;
                }
                let over = |n: u32, most: u32| {
                    let lo = (n as f64 * scale + 1e-9).floor() as u32;
                    let hi = ((n + 1) as f64 * scale - 1e-9).ceil() as u32;
                    lo..hi.clamp(lo + 1, most.max(lo + 1))
                };
                for ty in over(y, h) {
                    for tx in over(x, w) {
                        rows[ty as usize][tx as usize / 64] |= 1 << (tx % 64);
                    }
                }
            }
        }
        let cells = rows.iter().flatten().map(|r| r.count_ones() as u64).sum();
        Shape { w, h, rows, cells }
    }
}

/// [`pack`] in whichever order makes them fit: the large ones first, so that the small
/// ones find room in between.
fn pack_any(shapes: &[Shape], sheet: [u32; 2]) -> Option<Vec<[u32; 2]>> {
    let orders: [Order; 4] = [
        |s| ((s.w * s.h) as u64, s.h as u64),
        |s| (s.h as u64, s.w as u64),
        |s| (s.w.max(s.h) as u64, s.cells),
        |s| (s.cells, s.h as u64),
    ];
    orders.iter().find_map(|by| {
        let mut order: Vec<usize> = (0..shapes.len()).collect();
        order.sort_by_key(|i| std::cmp::Reverse(by(&shapes[*i])));
        let sorted: Vec<&Shape> = order.iter().map(|i| &shapes[*i]).collect();
        let places = pack(&sorted, sheet)?;
        let mut out = vec![[0; 2]; shapes.len()];
        for (i, p) in order.into_iter().zip(places) {
            out[i] = p;
        }
        Some(out)
    })
}

/// A place for each shape: the topmost, then leftmost one where it touches no other.
/// `None` if they don't all fit.
fn pack(shapes: &[&Shape], sheet: [u32; 2]) -> Option<Vec<[u32; 2]>> {
    // One word more, so that a shifted row never runs off the end.
    let words = sheet[0].div_ceil(64) as usize + 1;
    let mut taken = vec![vec![0u64; words]; sheet[1] as usize];
    // The words of a row moved right by `x`, with where each lands.
    fn moved(row: &[u64], x: u32) -> impl Iterator<Item = (usize, u64)> + '_ {
        let (at, by) = (x as usize / 64, x % 64);
        row.iter().enumerate().flat_map(move |(i, w)| {
            let over = if by == 0 { 0 } else { w >> (64 - by) };
            [(at + i, w << by), (at + i + 1, over)]
        })
    }
    let mut out = Vec::with_capacity(shapes.len());
    // Where the last shape of a size went: the next one like it can't go before that.
    let mut last: HashMap<(u32, u32, u64), u32> = HashMap::new();
    for s in shapes {
        if s.w > sheet[0] || s.h > sheet[1] {
            return None;
        }
        let solid = s.cells == s.w as u64 * s.h as u64;
        let like = (s.w, s.h, s.cells);
        let from = last.get(&like).copied().filter(|_| solid).unwrap_or(0);
        let free = |x: u32, y: u32| {
            s.rows
                .iter()
                .zip(&taken[y as usize..])
                .all(|(row, t)| moved(row, x).all(|(i, w)| w == 0 || t[i] & w == 0))
        };
        let (x, y) = (from..=sheet[1] - s.h)
            .flat_map(|y| (0..=sheet[0] - s.w).map(move |x| (x, y)))
            .find(|(x, y)| free(*x, *y))?;
        for (row, t) in s.rows.iter().zip(&mut taken[y as usize..]) {
            moved(row, x)
                .filter(|(_, w)| *w != 0)
                .for_each(|(i, w)| t[i] |= w);
        }
        last.insert(like, y);
        out.push([x, y]);
    }
    Some(out)
}

/// The colour at `uv`, averaged over `step` pixels where that is more than one.
fn sample(img: &RgbaImage, uv: [f64; 2], step: [f64; 2], clamp: bool) -> [u8; 4] {
    let size = [img.width() as i64, img.height() as i64];
    let at = |x: i64, y: i64| {
        let p = [x, y];
        let [x, y] = [0, 1].map(|k| {
            if clamp {
                p[k].clamp(0, size[k] - 1)
            } else {
                p[k].rem_euclid(size[k])
            }
        });
        img.get_pixel(x as u32, y as u32).0
    };
    let c = [0, 1].map(|k| uv[k] * size[k] as f64);
    if step.iter().all(|s| (s - 1.0).abs() < 1e-6) {
        return at(c[0].floor() as i64, c[1].floor() as i64);
    }
    let mut sum = [0.0; 4];
    let mut weight = 0.0;
    let mut add = |x: i64, y: i64, w: f64| {
        weight += w;
        for (s, v) in sum.iter_mut().zip(at(x, y)) {
            *s += v as f64 * w;
        }
    };
    // How much of each pixel lies under the spot; at least one pixel wide, which makes
    // it a smooth enlargement.
    let span = |k: usize| {
        let half = step[k].max(1.0) / 2.0;
        (c[k] - half, c[k] + half)
    };
    let ((x0, x1), (y0, y1)) = (span(0), span(1));
    let over = |i: i64, lo: f64, hi: f64| (hi.min(i as f64 + 1.0) - lo.max(i as f64)).max(0.0);
    for y in (y0.floor() as i64)..(y1.ceil() as i64) {
        for x in (x0.floor() as i64)..(x1.ceil() as i64) {
            add(x, y, over(x, x0, x1) * over(y, y0, y1));
        }
    }
    sum.map(|s| (s / weight).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame: a rectangle with a hole in it, three cells wide with its margins.
    fn frame(w: usize, h: usize) -> (Grid, Area) {
        let on = |x, y| {
            let inside = (1..w - 1).contains(&x) && (1..h - 1).contains(&y);
            inside && (x == 1 || y == 1 || x == w - 2 || y == h - 2)
        };
        let cells = (0..w * h).map(|i| on(i % w, i / w) as u32).collect();
        let area = Area {
            x: 0,
            y: 0,
            w: w as u32,
            h: h as u32,
        };
        let grid = Grid {
            w,
            h,
            cells,
            areas: vec![area],
        };
        (grid, area)
    }

    #[test]
    fn packed_shapes_never_touch_and_fill_holes() {
        let shapes: Vec<Shape> = [(90, 20), (70, 30), (60, 12), (8, 8), (8, 8), (5, 9), (3, 3)]
            .map(|(w, h)| frame(w, h))
            .iter()
            .map(|(g, a)| Shape::of(g, 0, a, 1.0))
            .collect();
        let at = pack(&shapes.iter().collect::<Vec<_>>(), [90, 64]).unwrap();
        let mut seen = BTreeSet::new();
        for (s, p) in shapes.iter().zip(&at) {
            for (y, row) in s.rows.iter().enumerate() {
                for x in (0..s.w).filter(|x| row[*x as usize / 64] >> (x % 64) & 1 == 1) {
                    let cell = (p[0] + x, p[1] + y as u32);
                    assert!(cell.0 < 90 && cell.1 < 64 && seen.insert(cell));
                }
            }
        }
        // The small ones went inside the first.
        assert!(at[2][1] < 20 && at[3][1] < 20);
        assert!(pack_any(&shapes, [64, 64]).is_none());
    }

    #[test]
    fn folding_moves_whole_triangles() {
        let t = fold([[2.25, -0.75], [2.5, -0.5], [3.0, -0.75]], false).unwrap();
        assert_eq!(t, [[0.25, 0.25], [0.5, 0.5], [1.0, 0.25]]);
        assert!(fold([[0.0, 0.0], [3.0, 0.0], [0.0, 1.0]], false).is_none());
        assert!(fold([[1.5, 0.0], [1.6, 0.0], [1.5, 0.1]], true).is_none());
    }
}
