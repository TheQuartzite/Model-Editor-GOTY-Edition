//! Small, careful edits to `.mdl` and `.mtl` files, the way the official Model
//! Editor offers them: LOD ranges and the texture LOD flag, the bounding box,
//! node transforms, material order and type, and Vehicle Store groups.
//!
//! Every edit changes only the bytes of the values it touches (or inserts one
//! new `key = value`), so comments and formatting stay as they were.

use crate::lua::{Edits, LuaFile, Node, ParseError, Span, Table, Value};
use crate::mdl::{mat_mul, Mdl, IDENTITY};
use crate::msh::MeshGeom;

/// A number as Lua text, short but exact enough for metres and matrices.
pub fn num(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn vec_lua(v: &[f64]) -> String {
    let parts: Vec<String> = v.iter().map(|x| num(*x)).collect();
    format!("{{ {}, }}", parts.join(", "))
}

/// Set `key = value` in the table written at `table` (a node whose value is a
/// table): replaces the old value, or inserts the pair before the closing brace.
pub fn set_field(edits: &mut Edits, src: &str, table: &Node, key: &str, value: &str) {
    let Some(t) = table.as_table() else { return };
    if let Some(old) = t.get(key) {
        edits.replace(old.span, value);
        return;
    }
    insert_field(edits, src, table, key, value);
}

fn insert_field(edits: &mut Edits, src: &str, table: &Node, key: &str, value: &str) {
    insert_entry(edits, src, table, &format!("{key} = {value}"));
}

/// Skip white space and comments from `at`.
fn skip_blank(src: &str, mut at: usize) -> usize {
    loop {
        let rest = &src[at..];
        at += rest.len() - rest.trim_start().len();
        let rest = &src[at..];
        if let Some(c) = rest.strip_prefix("--") {
            let level = c
                .strip_prefix('[')
                .map(|r| (r, r.len() - r.trim_start_matches('=').len()))
                .filter(|(r, n)| r[*n..].starts_with('['));
            let len = match level {
                Some((_, n)) => {
                    let close = format!("]{}]", "=".repeat(n));
                    rest.find(&close).map(|i| i + close.len())
                }
                None => rest.find('\n'),
            };
            at += len.unwrap_or(rest.len());
        } else {
            return at;
        }
    }
}

/// Just past the `,` or `;` that follows a value ending at `end`, if there is one.
fn after_separator(src: &str, end: usize) -> Option<usize> {
    let p = skip_blank(src, end);
    matches!(src.as_bytes().get(p), Some(b',' | b';')).then_some(p + 1)
}

/// Add `entry` (a value, or `key = value`) at the end of the table at `table`,
/// after any comments that belong to the entries before it.
pub(crate) fn insert_entry(edits: &mut Edits, src: &str, table: &Node, entry: &str) {
    let Some(t) = table.as_table() else { return };
    let at = |p: usize| Span { start: p, end: p };
    match t.entries.last() {
        None => edits.replace(at(table.span.start + 1), format!(" {entry}, ")),
        Some(last) => {
            // Entries that start a line of their own get one here too.
            let line = src[..last.value.span.start]
                .rfind('\n')
                .map_or(0, |i| i + 1);
            let indent: String = src[line..]
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let gap = if line > table.span.start && line > 0 {
                format!("\n{indent}")
            } else {
                " ".to_string()
            };
            match after_separator(src, last.value.span.end) {
                Some(p) => edits.replace(at(p), format!("{gap}{entry},")),
                None => edits.replace(at(last.value.span.end), format!(",{gap}{entry}")),
            }
        }
    }
}

/// Where the key of the pair whose value is `value` starts and ends
/// (`name`, or `["name"]`).
pub(crate) fn key_span(src: &str, value: Span) -> Option<Span> {
    let eq = src[..value.start].trim_end().strip_suffix('=')?;
    let end = eq.trim_end().len();
    let start = if src[..end].ends_with(']') {
        src[..end].rfind('[')?
    } else {
        src[..end]
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(0, |i| i + 1)
    };
    (start < end).then_some(Span { start, end })
}

/// Take out the entry that spans `start..end` (key included), with the comma
/// after it and, if it had lines of its own, those lines.
pub(crate) fn remove_entry(edits: &mut Edits, src: &str, start: usize, end: usize) {
    let end = after_separator(src, end).unwrap_or(end);
    let blank = |c: char| c == ' ' || c == '\t';
    let head = src[..start].trim_end_matches(blank);
    let tail = src[end..].trim_start_matches([' ', '\t', '\r']);
    let start = if head.ends_with('\n') && tail.starts_with('\n') {
        head.len() - 1
    } else {
        start
    };
    edits.replace(Span { start, end }, "");
}

/// Remove `key = value` (and a comma after it) from the table at `table`.
pub fn remove_field(edits: &mut Edits, src: &str, table: &Node, key: &str) {
    let Some(old) = table.as_table().and_then(|t| t.get(key)) else {
        return;
    };
    if let Some(k) = key_span(src, old.span) {
        remove_entry(edits, src, k.start, old.span.end);
    }
}

fn root_node(file: &LuaFile) -> &Node {
    &file.root
}

fn lod_nodes(mdl: &Mdl) -> Vec<&Node> {
    mdl.table()
        .get("lods")
        .and_then(Node::as_table)
        .map(|t| t.array().filter(|n| n.as_table().is_some()).collect())
        .unwrap_or_default()
}

/// Change one LOD's distance range and texture LOD flag. `None` leaves a value
/// alone; `Some(false)` for the flag removes it.
pub fn set_lod(
    mdl: &Mdl,
    lod: usize,
    visible_from: Option<f64>,
    visible_to: Option<f64>,
    texture_lod_base: Option<bool>,
) -> Result<String, ParseError> {
    let src = &mdl.file.src;
    let mut e = Edits::new();
    if let Some(node) = lod_nodes(mdl).get(lod) {
        if let Some(v) = visible_from {
            set_field(&mut e, src, node, "visibleFrom", &num(v));
        }
        if let Some(v) = visible_to {
            set_field(&mut e, src, node, "visibleTo", &num(v));
        }
        match texture_lod_base {
            Some(true) => set_field(&mut e, src, node, "textureLodBase", "true"),
            Some(false) => remove_field(&mut e, src, node, "textureLodBase"),
            None => {}
        }
    }
    e.apply(src)
}

/// Whether a LOD sets `textureLodBase`.
pub fn texture_lod_base(mdl: &Mdl, lod: usize) -> bool {
    lod_nodes(mdl)
        .get(lod)
        .and_then(|n| n.as_table())
        .and_then(|t| t.get("textureLodBase"))
        .is_some_and(|v| {
            matches!(v.value, Value::Bool(true)) || v.as_number().is_some_and(|n| n != 0.0)
        })
}

/// Write `boundingInfo = { bbMax = …, bbMin = … }`.
pub fn set_bounding_box(mdl: &Mdl, lo: [f64; 3], hi: [f64; 3]) -> Result<String, ParseError> {
    let src = &mdl.file.src;
    let mut e = Edits::new();
    let root = root_node(&mdl.file);
    match root.as_table().and_then(|t| t.get("boundingInfo")) {
        Some(b) if b.as_table().is_some() => {
            set_field(&mut e, src, b, "bbMax", &vec_lua(&hi));
            set_field(&mut e, src, b, "bbMin", &vec_lua(&lo));
        }
        _ => set_field(
            &mut e,
            src,
            root,
            "boundingInfo",
            &format!("{{ bbMax = {}, bbMin = {}, }}", vec_lua(&hi), vec_lua(&lo)),
        ),
    }
    e.apply(src)
}

/// The box around every mesh of every LOD (placed by the node transforms), and,
/// with `include_lights`, every light. `load` reads a mesh by the path written in
/// the `.mdl`. `None` if nothing could be measured.
pub fn compute_bounds(
    mdl: &Mdl,
    mut load: impl FnMut(&str) -> Option<MeshGeom>,
    include_lights: bool,
) -> Option<([f64; 3], [f64; 3])> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut grow = |p: [f64; 3]| {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    };
    let mut cache: std::collections::HashMap<String, Option<MeshGeom>> = Default::default();
    for lod in 0..mdl.lods().len() {
        for n in mdl.placed_nodes(lod) {
            let geom = cache.entry(n.mesh.clone()).or_insert_with(|| load(&n.mesh));
            let Some(g) = geom else { continue };
            let w = n.world;
            for sm in &g.submeshes {
                for p in &sm.positions {
                    let p = p.map(f64::from);
                    grow(
                        [0, 1, 2]
                            .map(|r| w[r] * p[0] + w[4 + r] * p[1] + w[8 + r] * p[2] + w[12 + r]),
                    );
                }
            }
        }
    }
    if include_lights {
        for p in crate::model_checks::light_positions(mdl) {
            grow(p);
        }
    }
    lo[0].is_finite().then_some((lo, hi))
}

/// Every node table of one LOD, parents before children (the order of
/// [`Mdl::nodes`]).
pub(crate) fn lod_node_tables(mdl: &Mdl, lod: usize) -> Vec<&Node> {
    fn visit<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
        out.push(n);
        if let Some(children) = n.as_table().and_then(|t| t.get_table("children")) {
            for c in children.array().filter(|c| c.as_table().is_some()) {
                visit(c, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(root) = lod_nodes(mdl)
        .get(lod)
        .and_then(|l| l.as_table())
        .and_then(|t| t.get("node"))
        .filter(|n| n.as_table().is_some())
    {
        visit(root, &mut out);
    }
    out
}

/// Set the `transf` of node `index` (as numbered by [`Mdl::nodes`]) in `lod`.
pub fn set_node_transf(
    mdl: &Mdl,
    lod: usize,
    index: usize,
    m: &[f64; 16],
) -> Result<String, ParseError> {
    let src = &mdl.file.src;
    let mut e = Edits::new();
    if let Some(node) = lod_node_tables(mdl, lod).get(index) {
        set_field(&mut e, src, node, "transf", &vec_lua(m));
    }
    e.apply(src)
}

/// A node that should draw another mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeMeshEdit {
    pub lod: usize,
    /// As numbered by [`Mdl::nodes`].
    pub node: usize,
    pub mesh: String,
    /// A material for one more sub-mesh, added after the node's others.
    pub add_material: Option<String>,
}

/// Point nodes at other meshes (and add their extra materials), all at once.
pub fn set_node_meshes(mdl: &Mdl, changes: &[NodeMeshEdit]) -> Result<String, ParseError> {
    let src = &mdl.file.src;
    let mut e = Edits::new();
    for c in changes {
        let nodes = lod_node_tables(mdl, c.lod);
        let Some(node) = nodes.get(c.node) else {
            continue;
        };
        set_field(&mut e, src, node, "mesh", &crate::lua::quote(&c.mesh));
        let Some(m) = &c.add_material else { continue };
        let m = crate::lua::quote(m);
        match node.as_table().and_then(|t| t.get("materials")) {
            // Straight after the last one, so a comma or comment there stays put.
            Some(list) if list.as_table().is_some_and(|t| t.array().next().is_some()) => {
                let end = list
                    .as_table()
                    .and_then(|t| t.array().last())
                    .map_or(list.span.end, |n| n.span.end);
                e.replace(Span { start: end, end }, format!(", {m}"));
            }
            Some(list) => e.replace(list.span, format!("{{ {m} }}")),
            None => set_field(&mut e, src, node, "materials", &format!("{{ {m} }}")),
        }
    }
    e.apply(src)
}

/// Translation, rotation (degrees about X, then Y, then Z) and scale, the way
/// the transform dialog shows a node's `transf`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trs {
    pub translate: [f64; 3],
    pub rotate_deg: [f64; 3],
    pub scale: [f64; 3],
}

impl Trs {
    pub fn to_matrix(&self) -> [f64; 16] {
        let [x, y, z] = self.rotate_deg.map(f64::to_radians);
        let (sx, cx, sy, cy, sz, cz) = (x.sin(), x.cos(), y.sin(), y.cos(), z.sin(), z.cos());
        // R = Rz × Ry × Rx, columns.
        let r = [
            [cy * cz, cy * sz, -sy],
            [sx * sy * cz - cx * sz, sx * sy * sz + cx * cz, sx * cy],
            [cx * sy * cz + sx * sz, cx * sy * sz - sx * cz, cx * cy],
        ];
        let mut m = IDENTITY;
        for c in 0..3 {
            for row in 0..3 {
                m[c * 4 + row] = r[c][row] * self.scale[c];
            }
        }
        m[12] = self.translate[0];
        m[13] = self.translate[1];
        m[14] = self.translate[2];
        m
    }

    /// Split a matrix into translation, rotation and scale (no shear).
    pub fn from_matrix(m: &[f64; 16]) -> Trs {
        let col = |c: usize| [m[c * 4], m[c * 4 + 1], m[c * 4 + 2]];
        let len = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let mut scale = [len(col(0)), len(col(1)), len(col(2))];
        // A mirrored matrix: put the flip on X.
        let c0 = col(0);
        let c1 = col(1);
        let c2 = col(2);
        let det = c0[0] * (c1[1] * c2[2] - c1[2] * c2[1]) - c1[0] * (c0[1] * c2[2] - c0[2] * c2[1])
            + c2[0] * (c0[1] * c1[2] - c0[2] * c1[1]);
        if det < 0.0 {
            scale[0] = -scale[0];
        }
        let n = |v: [f64; 3], s: f64| if s.abs() < 1e-12 { v } else { v.map(|x| x / s) };
        let r0 = n(c0, scale[0]);
        let r1 = n(c1, scale[1]);
        let r2 = n(c2, scale[2]);
        // r0 = (cy cz, cy sz, -sy), r1.z = sx cy, r2.z = cx cy
        let sy = (-r0[2]).clamp(-1.0, 1.0);
        let y = sy.asin();
        let (x, z) = if sy.abs() < 0.999_999 {
            (r1[2].atan2(r2[2]), r0[1].atan2(r0[0]))
        } else {
            // Gimbal lock: fold Z into X.
            ((-r2[1]).atan2(r1[1]), 0.0)
        };
        let clean = |v: f64| if v.abs() < 1e-9 { 0.0 } else { v };
        Trs {
            translate: [m[12], m[13], m[14]].map(clean),
            rotate_deg: [x, y, z].map(|a| clean(a.to_degrees())),
            scale: scale.map(clean),
        }
    }
}

/// A node's world transform helper, re-exported for the editor.
pub fn world_of(mdl: &Mdl, lod: usize, index: usize) -> [f64; 16] {
    let nodes = mdl.nodes(lod);
    let mut chain = Vec::new();
    let mut i = Some(index);
    while let Some(k) = i {
        let Some(n) = nodes.get(k) else { break };
        chain.push(n.local);
        i = n.parent;
    }
    chain.iter().rev().fold(IDENTITY, |acc, m| mat_mul(&acc, m))
}

// ---- Materials ----

/// Set a material's `type`.
pub fn set_material_type(mtl: &crate::mtl::Mtl, new_type: &str) -> Result<String, ParseError> {
    let src = &mtl.file.src;
    let mut e = Edits::new();
    set_field(
        &mut e,
        src,
        &mtl.file.root,
        "type",
        &crate::lua::quote(new_type),
    );
    e.apply(src)
}

/// A material's draw `order` (0 when not set).
pub fn material_order(mtl: &crate::mtl::Mtl) -> f64 {
    mtl.table().get_number("order").unwrap_or(0.0)
}

/// Set a material's draw `order`.
pub fn set_material_order(mtl: &crate::mtl::Mtl, order: f64) -> Result<String, ParseError> {
    let src = &mtl.file.src;
    let mut e = Edits::new();
    set_field(&mut e, src, &mtl.file.root, "order", &num(order));
    e.apply(src)
}

/// Texture maps the new type will probably not use, judged by name: a type
/// without `NRML_MAP` has no normal map, without `CBLEND` no recolour mask, and so on.
pub fn maps_dropped_by(new_type: &str, maps: &[String]) -> Vec<String> {
    let has = |part: &str| new_type.contains(part);
    maps.iter()
        .filter(|m| match m.as_str() {
            "map_normal" => !has("NRML_MAP"),
            "map_cblend_dirt_rust" | "map_cblend" => !has("CBLEND"),
            "map_dirt" | "map_rust" => !has("DIRT"),
            "map_op_1" | "map_op_2" => !has("_OP"),
            "map_ao" => !has("AO"),
            "map_lgt" | "map_id" => !has("LIGHT"),
            _ => false,
        })
        .cloned()
        .collect()
}

// ---- Vehicle Store groups ----

fn transport_vehicle(mdl: &Mdl) -> Option<&Node> {
    mdl.table()
        .get_table("metadata")?
        .get("transportVehicle")
        .filter(|n| n.as_table().is_some())
}

/// `metadata.transportVehicle.groupFileName`, if set.
pub fn group_file_name(mdl: &Mdl) -> Option<String> {
    transport_vehicle(mdl)?
        .as_table()?
        .get_str("groupFileName")
        .map(str::to_string)
}

/// Point this variant at a store group's menu model (relative to this `.mdl`),
/// or with `None`, take it out of the group.
pub fn set_group_file_name(mdl: &Mdl, group: Option<&str>) -> Result<String, String> {
    let src = &mdl.file.src;
    let tv = transport_vehicle(mdl).ok_or(
        "this model has no metadata.transportVehicle block, so it isn't sold in the Vehicle Store",
    )?;
    let mut e = Edits::new();
    match group {
        Some(g) => set_field(&mut e, src, tv, "groupFileName", &crate::lua::quote(g)),
        None => remove_field(&mut e, src, tv, "groupFileName"),
    }
    e.apply(src).map_err(|e| e.to_string())
}

/// Turn a copy of a variant into the group's menu model, which is never sold:
/// `multipleUnitOnly = true` and no `groupFileName` (docs: Vehicles → advanced).
pub fn make_menu_model(mdl: &Mdl) -> Result<String, String> {
    let src = &mdl.file.src;
    let tv = transport_vehicle(mdl).ok_or("this model has no metadata.transportVehicle block")?;
    let mut e = Edits::new();
    set_field(&mut e, src, tv, "multipleUnitOnly", "true");
    remove_field(&mut e, src, tv, "groupFileName");
    e.apply(src).map_err(|e| e.to_string())
}

/// Whether the model is never sold on its own (`multipleUnitOnly = true`).
pub fn is_multiple_unit_only(mdl: &Mdl) -> bool {
    transport_vehicle(mdl)
        .and_then(|t| t.as_table())
        .and_then(|t: &Table| t.get("multipleUnitOnly"))
        .is_some_and(|v| matches!(v.value, Value::Bool(true)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mdl::Mdl;

    const SRC: &str = r#"function data()
return {
	version = 2,
	-- a comment that must stay
	lods = {
		{
			node = { name = "root", children = {
				{ name = "body", mesh = "b.msh", materials = { "a.mtl" }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1 } },
			} },
			visibleFrom = 0, visibleTo = 100,
		},
		{ node = { name = "root" }, visibleFrom = 100, visibleTo = 500 },
	},
	metadata = {
		transportVehicle = { carrier = "RAIL", groupFileName = "old.mdl", filterTags = { "default" } },
		lightSourceList = { lights = { { transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 7,0,0,1 } } } },
	},
}
end
"#;

    #[test]
    fn edits_lods_keeping_the_rest() {
        let m = Mdl::parse(SRC).unwrap();
        let out = set_lod(&m, 1, Some(120.0), Some(900.5), Some(true)).unwrap();
        assert!(out.contains("-- a comment that must stay"));
        let m2 = Mdl::parse(out).unwrap();
        let l = m2.lods();
        assert_eq!(
            (l[1].visible_from, l[1].visible_to),
            (Some(120.0), Some(900.5))
        );
        assert!(texture_lod_base(&m2, 1));
        assert!(!texture_lod_base(&m2, 0));
        let out = set_lod(&m2, 1, None, None, Some(false)).unwrap();
        assert!(!texture_lod_base(&Mdl::parse(out).unwrap(), 1));
    }

    #[test]
    fn bounding_box_inserted_and_recalculated_with_lights() {
        let m = Mdl::parse(SRC).unwrap();
        let geom = || {
            let mut g = MeshGeom::default();
            g.submeshes.push(crate::msh::SubMeshGeom {
                positions: vec![[-1.0, -1.0, 0.0], [2.0, 1.0, 3.0]],
                ..Default::default()
            });
            Some(g)
        };
        let (lo, hi) = compute_bounds(&m, |_| geom(), false).unwrap();
        assert_eq!((lo, hi), ([-1.0, -1.0, 0.0], [2.0, 1.0, 3.0]));
        let (lo2, hi2) = compute_bounds(&m, |_| geom(), true).unwrap();
        assert_eq!((lo2, hi2[0]), (lo, 7.0));
        let out = set_bounding_box(&m, lo2, hi2).unwrap();
        let m2 = Mdl::parse(out).unwrap();
        assert_eq!(m2.bounding_box(), Some((lo2, hi2)));
        let out = set_bounding_box(&m2, [0.0; 3], [1.0; 3]).unwrap();
        assert_eq!(
            Mdl::parse(out.clone()).unwrap().bounding_box(),
            Some(([0.0; 3], [1.0; 3]))
        );
        assert_eq!(out.matches("boundingInfo").count(), 1);
    }

    #[test]
    fn node_transforms_round_trip() {
        let m = Mdl::parse(SRC).unwrap();
        let trs = Trs {
            translate: [1.5, -2.0, 0.25],
            rotate_deg: [10.0, 20.0, 30.0],
            scale: [1.0, 2.0, 1.0],
        };
        let back = Trs::from_matrix(&trs.to_matrix());
        for i in 0..3 {
            assert!((back.translate[i] - trs.translate[i]).abs() < 1e-9);
            assert!(
                (back.rotate_deg[i] - trs.rotate_deg[i]).abs() < 1e-6,
                "{back:?}"
            );
            assert!((back.scale[i] - trs.scale[i]).abs() < 1e-9);
        }
        let out = set_node_transf(&m, 0, 1, &trs.to_matrix()).unwrap();
        let m2 = Mdl::parse(out).unwrap();
        let n = &m2.nodes(0)[1];
        assert!((n.local[12] - 1.5).abs() < 1e-6);
        // A node without transf gets one.
        let out = set_node_transf(&m2, 1, 0, &trs.to_matrix()).unwrap();
        assert!((Mdl::parse(out).unwrap().nodes(1)[0].local[13] + 2.0).abs() < 1e-6);
    }

    #[test]
    fn store_groups() {
        let m = Mdl::parse(SRC).unwrap();
        assert_eq!(group_file_name(&m).as_deref(), Some("old.mdl"));
        let out = set_group_file_name(&m, Some("menu/head.mdl")).unwrap();
        let m2 = Mdl::parse(out).unwrap();
        assert_eq!(group_file_name(&m2).as_deref(), Some("menu/head.mdl"));
        let menu = Mdl::parse(make_menu_model(&m2).unwrap()).unwrap();
        assert!(is_multiple_unit_only(&menu));
        assert_eq!(group_file_name(&menu), None);
        assert!(menu.file.src.contains("filterTags = { \"default\" }"));
        let out = set_group_file_name(&m2, None).unwrap();
        assert_eq!(group_file_name(&Mdl::parse(out).unwrap()), None);
    }

    #[test]
    fn materials() {
        let mtl = crate::mtl::Mtl::parse(
            r#"function data() return { params = { }, type = "PHYSICAL_NRML_MAP" } end"#,
        )
        .unwrap();
        let out = set_material_type(&mtl, "PHYSICAL_NRML_MAP_CBLEND_DIRT").unwrap();
        let out = set_material_order(&crate::mtl::Mtl::parse(out).unwrap(), 2.0).unwrap();
        let m = crate::mtl::Mtl::parse(out).unwrap();
        assert_eq!(m.material_type(), Some("PHYSICAL_NRML_MAP_CBLEND_DIRT"));
        assert_eq!(material_order(&m), 2.0);
        assert_eq!(
            maps_dropped_by("PHYSICAL", &["map_normal".into(), "map_albedo".into()]),
            vec!["map_normal".to_string()]
        );
    }
}
