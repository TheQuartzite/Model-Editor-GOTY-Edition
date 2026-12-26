//! Making a vehicle shorter: take a section out along its length and draw what is
//! in front of it and behind it together, so that the cut ends meet.
//!
//! Both ends move by half the length taken out, so the middle of the vehicle stays
//! where it was. A part that is on one side as a whole, with everything attached to
//! it, is moved by its node: a bogie keeps its mesh, wheels and animations. A mesh
//! that reaches both sides gets a new file with its corners moved.
//!
//! What the metadata places by coordinates (lights, seats, labels, smoke, cameras,
//! cargo, bogie points, the bounding box) moves by the same rule.

use super::*;
use crate::mdl_edit::{num, remove_entry};
use crate::msh::RawMesh;
use crate::parts::loose_pieces;
use crate::tilt::ATTACHED;

/// One LOD with the section gone and its ends drawn together.
#[derive(Debug, Clone, Default)]
pub struct Joined {
    /// Changed meshes, by their place in the LOD's list, in their node's own space.
    pub meshes: Vec<(usize, RawMesh)>,
    /// Nodes that go as a whole.
    pub gone: Vec<bool>,
    /// How far each node moves along the vehicle, with what it is attached to.
    pub shift: Vec<f64>,
    /// Nodes whose mesh couldn't be read, so it isn't known where they reach.
    pub unread: Vec<String>,
}

/// The section between two places along the vehicle, across its full width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Section {
    pub from: f64,
    pub to: f64,
}

impl Section {
    pub fn length(&self) -> f64 {
        self.to - self.from
    }

    fn middle(&self) -> f64 {
        (self.from + self.to) / 2.0
    }

    /// As a box that is wide and high enough for everything.
    pub fn region(&self) -> Region {
        const FAR: f64 = 1e4;
        Region {
            lo: [self.from, -FAR, -FAR],
            hi: [self.to, FAR, FAR],
        }
    }

    /// How far something at `x` moves.
    fn moves(&self, x: f64) -> f64 {
        if x <= self.from {
            self.length() / 2.0
        } else if x >= self.to {
            -self.length() / 2.0
        } else {
            self.middle() - x
        }
    }

    fn holds(&self, x: f64) -> bool {
        x > self.from && x < self.to
    }
}

/// Which side of the section the drawn parts of something are on.
#[derive(Clone, Copy, Default, PartialEq)]
struct Sides {
    behind: bool,
    ahead: bool,
}

impl Sides {
    fn at(x: f64, middle: f64) -> Sides {
        Sides {
            behind: x < middle,
            ahead: x >= middle,
        }
    }

    fn add(&mut self, o: Sides) {
        self.behind |= o.behind;
        self.ahead |= o.ahead;
    }
}

/// The parts the section reaches.
pub fn reached(list: &[NodeMesh], section: &Section, choices: &Choices) -> Survey {
    survey(list, &section.region(), choices)
}

/// Why the section can't be taken out of one LOD, if it can't: a bogie or wheel is
/// in it, or nothing would be left at one end.
pub fn check(mdl: &Mdl, lod: usize, list: &[NodeMesh], section: &Section) -> Result<(), String> {
    if section.length() < 0.01 {
        return Err("the section has no length".into());
    }
    let bounds = Region::round(list.iter().flat_map(|m| m.corners()).flatten())
        .ok_or_else(|| format!("LOD {lod} draws nothing that can be cut"))?;
    if section.from <= bounds.lo[0] || section.to >= bounds.hi[0] {
        return Err("the section has to leave something of the vehicle at both ends".into());
    }
    let gear = running_gear(mdl, lod, list);
    for m in list.iter().filter(|m| gear[m.node]) {
        let Some(r) = Region::round(m.corners().iter().flatten()) else {
            continue;
        };
        if r.hi[0] > section.from && r.lo[0] < section.to {
            return Err(format!(
                "the section reaches \"{}\", a bogie or wheel, from {:.2} to {:.2} m",
                leaf(&m.node_path),
                r.lo[0],
                r.hi[0]
            ));
        }
    }
    Ok(())
}

/// Work out one LOD with the section taken out. Parts that aren't ticked stay
/// whole and go with the end they are nearest to.
pub fn joined(
    mdl: &Mdl,
    lod: usize,
    list: &[NodeMesh],
    section: &Section,
    choices: &Choices,
) -> Result<Joined, String> {
    check(mdl, lod, list, section)?;
    let nodes = mdl.nodes(lod);
    let region = section.region().off_corners(list);
    let own = Section {
        from: region.lo[0],
        to: region.hi[0],
    };
    let gone = whole_nodes(mdl, lod, list, &section.region(), choices);
    let mut meshes: BTreeMap<usize, RawMesh> =
        hollow(list, &region, choices, &gone)?.into_iter().collect();

    // Where every corner that is left goes, by mesh and sub-mesh.
    let mut ways: Vec<Vec<Vec<bool>>> = Vec::new();
    let mut sides = vec![Sides::default(); nodes.len()];
    for (mi, m) in list.iter().enumerate() {
        let mut of_mesh = Vec::new();
        if !gone[m.node] {
            let raw = meshes.get(&mi).unwrap_or(&m.raw);
            for si in 0..raw.submeshes.len() {
                let (way, seen) = ways_of(m, raw, si, own.middle(), !ticked(choices, &m.key(si)));
                sides[m.node].add(seen);
                of_mesh.push(way);
            }
        }
        ways.push(of_mesh);
    }
    let read: BTreeSet<usize> = list.iter().map(|m| m.node).collect();
    let mut unread = Vec::new();
    for n in mdl.placed_nodes(lod) {
        if read.contains(&n.node) {
            continue;
        }
        unread.push(leaf(&nodes[n.node].node_path).to_string());
        let x = world_of(mdl, lod, n.node)[12];
        sides[n.node].add(if own.holds(x) {
            Sides {
                behind: true,
                ahead: true,
            }
        } else {
            Sides::at(x, own.middle())
        });
    }
    // Children come after their parent, so going backwards sees them first.
    for i in (0..nodes.len()).rev() {
        if let Some(p) = nodes[i].parent {
            let s = sides[i];
            sides[p].add(s);
        }
    }
    let mut shift = vec![0.0; nodes.len()];
    for i in 0..nodes.len() {
        let Some(p) = nodes[i].parent else { continue };
        let x = world_of(mdl, lod, i)[12];
        shift[i] = match (shift[p] != 0.0, sides[i].behind, sides[i].ahead) {
            (true, ..) => shift[p],
            (_, true, true) => 0.0,
            (_, true, false) => section.length() / 2.0,
            (_, false, true) => -section.length() / 2.0,
            // It draws nothing: by its own place, if that is outside the section.
            (_, false, false) if section.holds(x) => 0.0,
            (_, false, false) => section.moves(x),
        };
    }

    for (mi, m) in list.iter().enumerate() {
        if gone[m.node] || shift[m.node] != 0.0 || sides[m.node] == Sides::default() {
            continue;
        }
        let raw = meshes.get(&mi).unwrap_or(&m.raw);
        let new = moved(m, raw, &ways[mi], section.length() / 2.0)
            .map_err(|e| format!("\"{}\" in LOD {lod}: {e}", leaf(&m.node_path)))?;
        meshes.insert(mi, new);
    }
    Ok(Joined {
        meshes: meshes.into_iter().collect(),
        gone,
        shift,
        unread,
    })
}

/// For each corner of a sub-mesh, whether it goes with the front end; and on which
/// sides it has any surface.
fn ways_of(m: &NodeMesh, raw: &RawMesh, si: usize, middle: f64, whole: bool) -> (Vec<bool>, Sides) {
    let mut seen = Sides::default();
    let (Some(index), Some(pos)) = (raw.submeshes[si].get("position"), raw.attr("position")) else {
        return (Vec::new(), seen);
    };
    let corners: Vec<[f32; 3]> = index
        .iter()
        .map(|i| {
            let k = *i as usize * pos.num_comp;
            let p = [0, 1, 2].map(|c| f64::from(pos.data[k + c]));
            apply(&m.world, p).map(|v| v as f32)
        })
        .collect();
    let triangles = corners.as_chunks::<3>().0;
    // Parts that stay whole go by the pieces that hang together, the others by the
    // triangle: none reaches across the section, as it was cut there.
    let ids: Vec<u32> = if whole {
        loose_pieces(&corners)
    } else {
        (0..triangles.len() as u32).collect()
    };
    let mut reach: HashMap<u32, [f64; 2]> = HashMap::new();
    for (t, id) in triangles.iter().zip(&ids) {
        let r = reach
            .entry(*id)
            .or_insert([f64::INFINITY, f64::NEG_INFINITY]);
        for p in t {
            *r = [r[0].min(p[0].into()), r[1].max(p[0].into())];
        }
    }
    let mut out = Vec::with_capacity(corners.len());
    for (t, id) in triangles.iter().zip(&ids) {
        let [lo, hi] = reach[id];
        let side = Sides::at((lo + hi) / 2.0, middle);
        // One without area only keeps a part from being empty.
        if t[0] != t[1] || t[1] != t[2] {
            seen.add(side);
        }
        out.extend([side.ahead; 3]);
    }
    (out, seen)
}

/// A mesh with its corners moved `by` metres towards the middle of the section. A
/// corner used on both sides is divided in two.
fn moved(m: &NodeMesh, raw: &RawMesh, ways: &[Vec<bool>], by: f64) -> Result<RawMesh, String> {
    let inv = invert(&m.world).ok_or("its node is scaled to nothing")?;
    let mut out = raw.clone();
    // Values without a list of their own are found by the positions' numbers.
    let tied: Vec<usize> = (0..out.attrs.len())
        .filter(|a| {
            let name = &out.attrs[*a].name;
            name != "position" && raw.submeshes.iter().any(|s| s.get(name).is_none())
        })
        .collect();
    let pos = out
        .attrs
        .iter()
        .position(|a| a.name == "position")
        .ok_or("it has no positions")?;
    let n = out.attrs[pos].len();
    if tied.iter().any(|a| out.attrs[*a].len() != n) {
        return Err("its values can't be told apart".into());
    }
    let mut first: Vec<Option<bool>> = vec![None; n];
    let mut second: HashMap<u32, u32> = HashMap::new();
    for (s, way) in out.submeshes.iter_mut().zip(ways) {
        for (i, ahead) in s.get_mut("position").into_iter().flatten().zip(way) {
            let old = *i as usize;
            let w = *first[old].get_or_insert(*ahead);
            if w == *ahead {
                continue;
            }
            *i = *second.entry(*i).or_insert_with(|| {
                let mut new = 0;
                for a in std::iter::once(pos).chain(tied.iter().copied()) {
                    let item = out.attrs[a].get(old).unwrap_or_default().to_vec();
                    let id = out.attrs[a].push(&item);
                    if a == pos {
                        new = id;
                    }
                }
                new
            });
        }
    }
    let p = &mut out.attrs[pos];
    let size = p.num_comp;
    let mut shift = |i: usize, ahead: bool| {
        let by = if ahead { -by } else { by };
        for (v, inv) in p.data[i * size..].iter_mut().zip(&inv[..3]) {
            *v = (f64::from(*v) + inv * by) as f32;
        }
    };
    for (i, w) in first.iter().enumerate() {
        if let Some(w) = w {
            shift(i, *w);
        }
    }
    for (old, new) in &second {
        if let Some(w) = first[*old as usize] {
            shift(*new as usize, !w);
        }
    }
    Ok(out)
}

/// Take the section out of every LOD and close the gap.
pub fn shorten(
    ws: &Workspace,
    file: &Path,
    at: &Resolved,
    mdl: &Mdl,
    model: &CutModel,
    section: &Section,
    choices: &Choices,
) -> Result<Change, String> {
    let mut w = Work::new(ws, file, at, mdl)?;
    let mut lods = Vec::new();
    for (lod, list) in model.lods.iter().enumerate() {
        lods.push(joined(mdl, lod, list, section, choices)?);
    }
    let first = lods.first().ok_or("this model has no meshes")?;

    let mut e = Edits::new();
    for (lod, j) in lods.iter().enumerate() {
        let nodes = mdl.nodes(lod);
        let tables = lod_node_tables(mdl, lod);
        for (i, n) in nodes.iter().enumerate() {
            let by = j.shift[i];
            if by == 0.0 || n.parent.is_some_and(|p| j.shift[p] != 0.0) {
                continue;
            }
            let own = tables[i].as_table().and_then(|t| t.get("transf"));
            if own.is_some_and(|m| numbers(m.as_table()).is_none_or(|m| m.len() != 16)) {
                return Err(format!(
                    "the transf of \"{}\" couldn't be read",
                    leaf(&n.node_path)
                ));
            }
            let up = n.parent.map_or(IDENTITY, |p| world_of(mdl, lod, p));
            let m = slid(&up, by, &n.local)
                .ok_or_else(|| format!("\"{}\" is scaled to nothing", leaf(&n.node_path)))?;
            set_field(&mut e, &mdl.file.src, tables[i], "transf", &mat_lua(&m));
        }
        for name in &j.unread {
            w.notes.insert(format!(
                "\"{name}\" can't be cut, so check where it is now."
            ));
        }
    }
    let mut meta = Meta {
        mdl,
        section,
        joined: first,
        e,
        out: BTreeMap::new(),
        to_join: BTreeMap::new(),
        notes: BTreeSet::new(),
    };
    meta.all()?;
    let Meta {
        e,
        out,
        to_join,
        notes,
        ..
    } = meta;
    w.notes.extend(notes);
    for (word, n) in out {
        w.notes.insert(format!(
            "Took out {} that sat in the section.",
            plural(n, word)
        ));
    }
    for (word, n) in to_join {
        w.notes.insert(format!(
            "{} sat in the section and moved to the join. Check where it should be.",
            plural(n, word)
        ));
    }
    let text = e.apply(&mdl.file.src).map_err(|e| e.to_string())?;
    w.take(text)?;

    let mut meshes: Vec<RawMesh> = Vec::new();
    let mut uses = Vec::new();
    let mut targets = Vec::new();
    for (lod, j) in lods.into_iter().enumerate() {
        for node in topmost(mdl, lod, &j.gone) {
            targets.push(Target { lod, node });
        }
        for (mi, raw) in j.meshes {
            // LODs often share a mesh.
            let id = meshes.iter().position(|m| *m == raw).unwrap_or_else(|| {
                meshes.push(raw);
                meshes.len() - 1
            });
            uses.push((lod, model.lods[lod][mi].node, id));
        }
    }
    if !uses.is_empty() {
        let refs = w.add_meshes("s", &meshes)?;
        let edits: Vec<NodeMeshEdit> = uses
            .into_iter()
            .map(|(lod, node, id)| NodeMeshEdit {
                lod,
                node,
                mesh: refs[id].clone(),
                add_material: None,
            })
            .collect();
        let text = mdl_edit::set_node_meshes(&w.mdl, &edits).map_err(|e| e.to_string())?;
        w.take(text)?;
    }
    if !targets.is_empty() {
        let c = parts::remove_parts(
            &w.mdl,
            &targets,
            RemoveOptions {
                with_children: true,
                lights_and_labels: true,
            },
        )?;
        w.notes.extend(c.notes);
        w.take(c.text)?;
    }
    let what = format!("Made {} {:.2} m shorter", w.stem, section.length());
    Ok(w.done(what))
}

/// `local`, which sits on something placed at `on`, moved `by` metres along the
/// vehicle.
fn slid(on: &[f64; 16], by: f64, local: &[f64; 16]) -> Option<[f64; 16]> {
    let inv = invert(on)?;
    let mut m = *local;
    for c in 0..3 {
        m[12 + c] += inv[c] * by;
    }
    Some(m)
}

pub(super) fn numbers(t: Option<&Table>) -> Option<Vec<f64>> {
    t?.array().map(Node::as_number).collect()
}

/// Nothing is turned: its x runs along the vehicle's.
fn along(m: &[f64; 16]) -> bool {
    m[0].abs() > 1e-6 && [1, 2, 4, 8].iter().all(|i| m[*i].abs() < 1e-6)
}

/// Moves what the metadata places by coordinates.
struct Meta<'a> {
    mdl: &'a Mdl,
    section: &'a Section,
    joined: &'a Joined,
    e: Edits,
    /// How many of each were in the section and went with it.
    out: BTreeMap<&'static str, usize>,
    /// How many were in the section and now sit where the ends meet.
    to_join: BTreeMap<&'static str, usize>,
    notes: BTreeSet<String>,
}

impl Meta<'_> {
    fn set(&mut self, table: &Node, key: &str, value: &str) {
        set_field(&mut self.e, &self.mdl.file.src, table, key, value);
    }

    fn unchanged(&mut self, what: &str) {
        self.notes.insert(format!(
            "The {what} couldn't be read, so it is as it was. Check it."
        ));
    }

    /// The node an entry sits on, by name or number.
    fn node(&self, on: Option<&Node>) -> Option<usize> {
        let nodes = self.mdl.nodes(0);
        let on = on?;
        match on.as_str() {
            Some(s) => nodes.iter().position(|n| leaf(&n.node_path) == s),
            None => on
                .as_number()
                .map(|n| n as usize)
                .filter(|n| *n < nodes.len()),
        }
    }

    fn all(&mut self) -> Result<(), String> {
        let mdl = self.mdl;
        let root = mdl.table();
        if let Some(b) = root.get("boundingInfo") {
            self.span(b, "bounding box");
        }
        if let Some(c) = root.get("collider") {
            self.collider(c);
        }
        let Some(meta) = root.get_table("metadata") else {
            return Ok(());
        };
        if let Some(b) = meta.get("extent") {
            self.span(b, "extent");
        }
        for (block, list, key) in ATTACHED {
            let Some(b) = meta.get_table(block) else {
                continue;
            };
            let word = match list {
                "seats" => "seat",
                "labels" => "label",
                "lights" => "light source",
                "emitters" => "particle emitter",
                _ => "camera",
            };
            // The seats may be listed twice, and count once.
            let twice = block == "transportVehicle" && meta.get_table("seatProvider").is_some();
            let before = self.out.clone();
            if let Some(n) = b.get(list) {
                self.entries(n, key, b.get(key), word);
            }
            if twice {
                self.out = before;
            }
        }
        if let Some(l) = meta.get_table("loadIndicator") {
            if let Some(s) = l.get("slots") {
                self.entries(s, "group", None, "cargo slot");
            }
            for (_, c) in l.get_table("configs").into_iter().flat_map(Table::named) {
                let Some(c) = c.as_table() else { continue };
                if let Some(b) = c.get("cargoBay") {
                    self.bay(b);
                }
                if let Some(s) = c.get_table("cargoSlots").and_then(|s| s.get("slots")) {
                    self.entries(s, "group", None, "cargo slot");
                }
                if c.get("cargoLanes").is_some() {
                    self.unchanged("path of the cargo lanes");
                }
            }
        }
        if let Some(t) = meta
            .get_table("transportVehicle")
            .and_then(|t| t.get_table("entrances"))
        {
            for p in t.array().filter_map(Node::as_table) {
                if let Some(p) = p.get("path") {
                    self.points(p, "path to an entrance");
                }
            }
        }
        if let Some(l) = meta
            .get_table("waterVehicle")
            .and_then(|w| w.get("waterLine"))
        {
            self.points(l, "water line");
        }
        for (k, v) in meta.named().filter(|(k, _)| k.ends_with("Vehicle")) {
            let v = v.as_table();
            let many = v.and_then(|v| v.get_table("configs"));
            let lists = v
                .and_then(|v| v.get_table("config"))
                .into_iter()
                .chain(
                    many.into_iter()
                        .flat_map(Table::array)
                        .filter_map(Node::as_table),
                )
                .filter_map(|c| c.get_table("fakeBogies"));
            for b in lists
                .into_iter()
                .flat_map(Table::array)
                .filter_map(Node::as_table)
                .flat_map(Table::array)
            {
                self.fake_bogie(b, k)?;
            }
        }
        Ok(())
    }

    /// A box with `bbMin` and `bbMax` in model space.
    fn span(&mut self, b: &Node, what: &str) {
        for key in ["bbMin", "bbMax"] {
            let x = b
                .as_table()
                .and_then(|t| t.get_table(key))
                .and_then(|t| t.array().next());
            match x.and_then(|n| n.as_number().map(|v| (n, v))) {
                Some((n, v)) => self.e.replace(n.span, num(v + self.section.moves(v))),
                None => return self.unchanged(what),
            }
        }
    }

    /// Points in model space, as `{ x, y, … }` each or one flat list of x and y.
    fn points(&mut self, list: &Node, what: &str) {
        let Some(t) = list.as_table() else {
            return self.unchanged(what);
        };
        let flat = t.array().all(|n| n.as_number().is_some());
        let each: Vec<Option<&Node>> = if flat {
            t.array().step_by(2).map(Some).collect()
        } else {
            t.array()
                .map(|p| p.as_table().and_then(|p| p.array().next()))
                .collect()
        };
        for n in each {
            match n.and_then(|n| n.as_number().map(|v| (n, v))) {
                Some((n, v)) => self.e.replace(n.span, num(v + self.section.moves(v))),
                None => return self.unchanged(what),
            }
        }
    }

    fn collider(&mut self, c: &Node) {
        let Some(t) = c.as_table() else { return };
        let params = t.get("params");
        let half = numbers(
            params
                .and_then(Node::as_table)
                .and_then(|p| p.get_table("halfExtents")),
        );
        let m: Option<[f64; 16]> = match t.get_table("transf") {
            None => Some(IDENTITY),
            m => numbers(m).and_then(|m| m.try_into().ok()),
        };
        match (t.get_str("type"), half.as_deref(), m, params) {
            (Some("BOX"), Some([x, y, z]), Some(mut m), Some(p)) if along(&m) => {
                let reach = (x * m[0]).abs();
                let ends = [m[12] - reach, m[12] + reach].map(|v| v + self.section.moves(v));
                m[12] = (ends[0] + ends[1]) / 2.0;
                let x = (ends[1] - ends[0]) / 2.0 / m[0].abs();
                self.set(c, "transf", &mat_lua(&m));
                let half = format!("{{ {}, {}, {} }}", num(x), num(*y), num(*z));
                self.set(p, "halfExtents", &half);
            }
            (Some("POINT_CLOUD"), _, _, Some(p)) => {
                match p.as_table().and_then(|p| p.get("points")) {
                    Some(l)
                        if l.as_table()
                            .is_some_and(|l| l.array().all(|p| p.as_table().is_some())) =>
                    {
                        self.points(l, "collider")
                    }
                    _ => self.unchanged("collider"),
                }
            }
            // It goes by the meshes.
            (Some("MESH") | None, ..) => {}
            _ => self.unchanged("collider"),
        }
    }

    /// The box cargo fills, in the space of its node.
    fn bay(&mut self, b: &Node) {
        let Some(t) = b.as_table() else { return };
        let on = self.node(t.get("childId"));
        if on.is_some_and(|i| self.joined.shift[i] != 0.0) {
            return;
        }
        let w = on.map_or(IDENTITY, |i| world_of(self.mdl, 0, i));
        if !along(&w) {
            return self.unchanged("cargo bay");
        }
        for key in ["bbMin", "bbMax"] {
            let x = t.get_table(key).and_then(|t| t.array().next());
            match x.and_then(|n| n.as_number().map(|v| (n, v))) {
                Some((n, v)) => {
                    let by = self.section.moves(w[0] * v + w[12]) / w[0];
                    self.e.replace(n.span, num(v + by));
                }
                None => return self.unchanged("cargo bay"),
            }
        }
    }

    /// A place the game puts a bogie: `position` on the track, and its pivot
    /// `offset` metres from there.
    fn fake_bogie(&mut self, b: &Node, block: &str) -> Result<(), String> {
        let Some(t) = b.as_table() else { return Ok(()) };
        if ["position", "offset"]
            .iter()
            .any(|k| t.get(k).is_some_and(|n| n.as_number().is_none()))
        {
            self.unchanged("place of a bogie");
            return Ok(());
        }
        let position = t.get_number("position").unwrap_or(0.0);
        let pivot = position + t.get_number("offset").unwrap_or(0.0);
        if self.section.holds(position) && position != 0.0 {
            return Err(format!(
                "{block} has a bogie at {position:.2} m, which is in the section"
            ));
        }
        // One at the very middle turns with the whole vehicle.
        let new = |x: f64| {
            if x == 0.0 {
                0.0
            } else {
                x + self.section.moves(x)
            }
        };
        let (p, o) = (new(position), new(pivot) - new(position));
        for (key, before, now) in [("position", position, p), ("offset", pivot - position, o)] {
            if (before - now).abs() > 1e-9 {
                self.set(b, key, &num(now));
            }
        }
        Ok(())
    }

    /// A list of things that each sit on a node.
    fn entries(&mut self, list: &Node, key: &str, usual: Option<&Node>, word: &'static str) {
        let Some(t) = list.as_table() else { return };
        for n in t.array() {
            let Some(t) = n.as_table() else { continue };
            let on = t.get(key).filter(|k| k.as_str() != Some("")).or(usual);
            let on = self.node(on);
            let stays = matches!(word, "camera" | "cargo slot");
            if let Some(i) = on {
                if self.joined.gone[i] {
                    // Lights and labels are taken out along with the part.
                    let with_part =
                        matches!(word, "label" | "light source") && t.get_str(key).is_some();
                    if !with_part && !stays {
                        self.drop(n, word);
                    }
                    continue;
                }
                if self.joined.shift[i] != 0.0 {
                    continue;
                }
            }
            if is_scripted(n) {
                self.unchanged(&format!("place of a {word}"));
                continue;
            }
            let w = on.map_or(IDENTITY, |i| world_of(self.mdl, 0, i));
            if word == "particle emitter" {
                self.emitter(n, &w);
                continue;
            }
            let local = match t.get_table("transf") {
                None => Some(IDENTITY),
                m => numbers(m).and_then(|m| m.try_into().ok()),
            };
            let Some(local) = local else {
                self.unchanged(&format!("place of a {word}"));
                continue;
            };
            // A label is placed by its corner.
            let mut p = [0.0; 3];
            if word == "label" {
                if let Some([x, y, ..]) = numbers(t.get_table("size")).as_deref() {
                    p = [x / 2.0, y / 2.0, 0.0];
                }
            }
            let x = apply(&mat_mul(&w, &local), p)[0];
            if self.section.holds(x) {
                if !stays {
                    self.drop(n, word);
                    continue;
                }
                *self.to_join.entry(word).or_default() += 1;
            }
            match slid(&w, self.section.moves(x), &local) {
                Some(m) => self.set(n, "transf", &mat_lua(&m)),
                None => self.unchanged(&format!("place of a {word}")),
            }
        }
    }

    fn drop(&mut self, n: &Node, word: &'static str) {
        remove_entry(&mut self.e, &self.mdl.file.src, n.span.start, n.span.end);
        *self.out.entry(word).or_default() += 1;
    }

    fn emitter(&mut self, n: &Node, w: &[f64; 16]) {
        const WORD: &str = "particle emitter";
        let Some(t) = n.as_table() else { return };
        let field = t.get("position");
        let value = field
            .and_then(Node::as_table)
            .and_then(|f| f.get("value"))
            .or(field);
        let at: Option<[f64; 3]> = match value {
            None => Some([0.0; 3]),
            Some(v) => numbers(v.as_table()).and_then(|v| v.try_into().ok()),
        };
        let (Some(p), Some(inv)) = (at, invert(w)) else {
            return self.unchanged("place of a particle emitter");
        };
        let x = apply(w, p)[0];
        if self.section.holds(x) {
            *self.to_join.entry(WORD).or_default() += 1;
        }
        let by = self.section.moves(x);
        let new = [0, 1, 2].map(|c| num(p[c] + inv[c] * by)).join(", ");
        let new = format!("{{ {new} }}");
        match value {
            Some(v) => self.e.replace(v.span, new),
            None => self.set(n, "position", &new),
        }
    }
}
