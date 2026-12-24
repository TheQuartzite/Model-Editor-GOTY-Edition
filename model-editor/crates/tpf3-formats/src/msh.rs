//! `.msh` mesh index files.
//!
//! A mesh is a small text index (`.msh`) next to a binary blob (`.msh.blob`).
//! [`load_geometry`] reads one as flat triangles for drawing. [`RawMesh`] keeps
//! everything (every attribute, every index list, unknown keys) and writes it
//! back, for features that add or change meshes. A base game mesh read and
//! written again comes out byte for byte the same.
//!
//! Layout, as read from shipped files (the official docs only sketch it):
//!
//! ```lua
//! function data() return {
//!   subMeshes = {
//!     { indices = { position = { count = 216, offset = 1008 },   -- bytes, uint32
//!                   normal   = { count = 216, offset = 1224 },
//!                   uv0      = { ... }, tangent = { ... } } },
//!   },
//!   vertexAttr = {
//!     position = { count = 264, numComp = 3, offset = 0 },        -- bytes, float32
//!     normal   = { ... numComp = 3 }, uv0 = { ... numComp = 2 }, tangent = { ... numComp = 4 },
//!   },
//! } end
//! ```
//!
//! The blob is little-endian. Every attribute has its own index list, so a
//! triangle corner takes its position from `position[indices.position[i]]`, its
//! normal from `normal[indices.normal[i]]` and so on (like an OBJ file).

use crate::lua::{LuaFile, Table};

/// The blob that belongs to a mesh index: `body.msh` → `body.msh.blob`.
pub fn blob_path(msh_path: &str) -> String {
    format!("{msh_path}.blob")
}

/// Number of sub-meshes, if the index can be read. `None` means "couldn't tell",
/// which is not an error.
pub fn submesh_count(src: &str) -> Option<usize> {
    let f = LuaFile::parse(src).ok()?;
    let t = f.table();
    t.get_table("subMeshes").map(|s| s.array().count())
}

/// Names of the vertex attributes a mesh has (`position`, `uv1`, `jointWeights`…).
/// `None` means the index couldn't be read.
pub fn vertex_attrs(src: &str) -> Option<Vec<String>> {
    let f = LuaFile::parse(src).ok()?;
    let t = f.table().get_table("vertexAttr")?;
    Some(t.named().map(|(k, _)| k.to_string()).collect())
}

/// One part of a mesh, as a flat triangle list (every three corners make a triangle).
#[derive(Debug, Clone, Default)]
pub struct SubMeshGeom {
    pub positions: Vec<[f32; 3]>,
    /// Empty if the mesh has no normals.
    pub normals: Vec<[f32; 3]>,
    /// Empty if the mesh has no `uv0`.
    pub uvs: Vec<[f32; 2]>,
    /// Tangent direction (xyz of `tangent`); empty if the mesh has none.
    pub tangents: Vec<[f32; 3]>,
}

#[derive(Debug, Clone, Default)]
pub struct MeshGeom {
    pub submeshes: Vec<SubMeshGeom>,
}

struct Attr<'a> {
    name: &'a str,
    floats: Vec<f32>,
    num_comp: usize,
}

fn field(t: &Table, what: &str, key: &str) -> Result<usize, String> {
    let n = t
        .get_number(key)
        .ok_or_else(|| format!("{what} has no readable `{key}`"))?;
    if n < 0.0 || n.fract() != 0.0 {
        return Err(format!("{what} has `{key} = {n}`, expected a whole number"));
    }
    Ok(n as usize)
}

/// `count` bytes from `offset`, checked against the blob, as little-endian u32 words.
fn words(blob: &[u8], t: &Table, what: &str) -> Result<Vec<u32>, String> {
    let offset = field(t, what, "offset")?;
    let count = field(t, what, "count")?;
    if count % 4 != 0 {
        return Err(format!(
            "{what}: count = {count} bytes isn't a multiple of 4"
        ));
    }
    let end = offset
        .checked_add(count)
        .filter(|e| *e <= blob.len())
        .ok_or_else(|| {
            format!(
                "{what}: bytes {offset}..{} are past the end of the blob ({} bytes)",
                offset.saturating_add(count),
                blob.len()
            )
        })?;
    Ok(blob[offset..end]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect())
}

fn attr<'a>(blob: &[u8], attrs: &Table, name: &'a str) -> Result<Option<Attr<'a>>, String> {
    let Some(t) = attrs.get_table(name) else {
        return Ok(None);
    };
    let what = format!("vertexAttr.{name}");
    let num_comp = field(t, &what, "numComp")?;
    if num_comp == 0 || num_comp > 4 {
        return Err(format!("{what}: numComp = {num_comp}, expected 1 to 4"));
    }
    let floats = words(blob, t, &what)?
        .into_iter()
        .map(f32::from_bits)
        .collect();
    Ok(Some(Attr {
        name,
        floats,
        num_comp,
    }))
}

/// Read a mesh's geometry from its `.msh` text and `.msh.blob` bytes.
///
/// Errors say exactly which field or byte range was wrong, so a crash log or the
/// preview's problem list is enough to see what happened.
pub fn load_geometry(msh_src: &str, blob: &[u8]) -> Result<MeshGeom, String> {
    let f = LuaFile::parse(msh_src).map_err(|e| format!("the .msh isn't readable: {e}"))?;
    let t = f.table();
    let attrs = t
        .get_table("vertexAttr")
        .ok_or("the .msh has no `vertexAttr` table")?;
    let pos = attr(blob, attrs, "position")?.ok_or("the .msh has no vertexAttr.position")?;
    if pos.num_comp != 3 {
        return Err(format!(
            "vertexAttr.position has numComp = {}, expected 3",
            pos.num_comp
        ));
    }
    let nrm = attr(blob, attrs, "normal")?.filter(|a| a.num_comp == 3);
    let tan = attr(blob, attrs, "tangent")?.filter(|a| a.num_comp >= 3);
    // `uv0` in every TPF3 file seen; the others are a guess for converted meshes.
    let mut uv = None;
    for name in ["uv0", "uv", "texCoord0", "texcoord0", "uv1"] {
        if let Some(a) = attr(blob, attrs, name)?.filter(|a| a.num_comp >= 2) {
            uv = Some(a);
            break;
        }
    }
    let subs = t
        .get_table("subMeshes")
        .ok_or("the .msh has no `subMeshes` table")?;
    let mut out = MeshGeom::default();
    for (si, sub) in subs.array().enumerate() {
        let what = format!("subMeshes[{}]", si + 1);
        let idx = sub
            .as_table()
            .and_then(|s| s.get_table("indices"))
            .ok_or_else(|| format!("{what} has no `indices` table"))?;
        let list = |name: &str| -> Result<Option<Vec<u32>>, String> {
            idx.get_table(name)
                .map(|t| words(blob, t, &format!("{what}.indices.{name}")))
                .transpose()
        };
        let pi = list("position")?.ok_or_else(|| format!("{what} has no indices.position"))?;
        if pi.len() % 3 != 0 {
            return Err(format!(
                "{what}.indices.position has {} entries, not a multiple of 3 (triangles)",
                pi.len()
            ));
        }
        let gather = |a: &Attr, ix: &[u32], n: usize| -> Result<Vec<[f32; 3]>, String> {
            let items = a.floats.len() / a.num_comp;
            ix.iter()
                .map(|&i| {
                    let i = i as usize;
                    if i >= items {
                        return Err(format!(
                            "{what}.indices.{} points at item {i} but vertexAttr.{} has only {items}",
                            a.name, a.name
                        ));
                    }
                    let s = &a.floats[i * a.num_comp..];
                    let mut v = [0.0; 3];
                    v[..n].copy_from_slice(&s[..n]);
                    Ok(v)
                })
                .collect()
        };
        let positions = gather(&pos, &pi, 3)?;
        // A missing per-attribute list falls back to the position indices.
        let with = |a: &Option<Attr>, name: &str, n: usize| -> Result<Vec<[f32; 3]>, String> {
            let Some(a) = a else { return Ok(Vec::new()) };
            let ix = list(name)?.unwrap_or_else(|| pi.clone());
            if ix.len() != pi.len() {
                return Err(format!(
                    "{what}.indices.{name} has {} entries but indices.position has {}",
                    ix.len(),
                    pi.len()
                ));
            }
            gather(a, &ix, n)
        };
        let normals = with(&nrm, "normal", 3)?;
        let uv_name = uv.as_ref().map_or("uv0", |a| a.name);
        let uvs = with(&uv, uv_name, 2)?
            .into_iter()
            .map(|v| [v[0], v[1]])
            .collect();
        // Tangents are only an overlay: a broken list doesn't stop the mesh.
        let tangents = with(&tan, "tangent", 3).unwrap_or_default();
        out.submeshes.push(SubMeshGeom {
            positions,
            normals,
            uvs,
            tangents,
        });
    }
    Ok(out)
}

/// A mesh as it is stored: named vertex attributes, and per sub-mesh one index
/// list for each. Reading and writing loses nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawMesh {
    /// In blob order. The game's own files use position, uv0, normal, tangent.
    pub attrs: Vec<RawAttr>,
    pub submeshes: Vec<RawSubMesh>,
    /// Other keys of the `.msh` with their Lua text, kept as written.
    pub extra: Vec<(String, String)>,
}

/// One `vertexAttr` entry.
#[derive(Debug, Clone, PartialEq)]
pub struct RawAttr {
    pub name: String,
    /// Floats per item: 3 for positions, 2 for UVs, 4 for tangents.
    pub num_comp: usize,
    pub data: Vec<f32>,
}

impl RawAttr {
    pub fn new(name: &str, num_comp: usize) -> Self {
        RawAttr {
            name: name.into(),
            num_comp,
            data: Vec::new(),
        }
    }

    /// Number of items (positions, UVs…), which is what index lists count.
    pub fn len(&self) -> usize {
        self.data.len() / self.num_comp.max(1)
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Item `i`, if there is one.
    pub fn get(&self, i: usize) -> Option<&[f32]> {
        self.data.chunks_exact(self.num_comp.max(1)).nth(i)
    }

    /// Add an item and return its index.
    pub fn push(&mut self, item: &[f32]) -> u32 {
        assert_eq!(item.len(), self.num_comp, "{} item size", self.name);
        self.data.extend_from_slice(item);
        (self.len() - 1) as u32
    }
}

/// One `subMeshes` entry: three indices per triangle in every list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawSubMesh {
    /// Attribute name and its index list, in blob order.
    pub indices: Vec<(String, Vec<u32>)>,
    /// Keys other than `indices` with their Lua text.
    pub extra: Vec<(String, String)>,
}

impl RawSubMesh {
    pub fn get(&self, attr: &str) -> Option<&Vec<u32>> {
        self.indices.iter().find(|(n, _)| n == attr).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, attr: &str) -> Option<&mut Vec<u32>> {
        self.indices
            .iter_mut()
            .find(|(n, _)| n == attr)
            .map(|(_, v)| v)
    }
}

fn extras(
    f: &LuaFile,
    t: &Table,
    known: &[&str],
    what: &str,
) -> Result<Vec<(String, String)>, String> {
    if t.named().count() + t.array().count() != t.entries.len() {
        return Err(format!("{what} has a key this editor can't keep"));
    }
    Ok(t.named()
        .filter(|(k, _)| !known.contains(k))
        .map(|(k, n)| (k.to_string(), f.text(n.span).to_string()))
        .collect())
}

impl RawMesh {
    pub fn attr(&self, name: &str) -> Option<&RawAttr> {
        self.attrs.iter().find(|a| a.name == name)
    }

    pub fn attr_mut(&mut self, name: &str) -> Option<&mut RawAttr> {
        self.attrs.iter_mut().find(|a| a.name == name)
    }

    /// Read a `.msh` and its blob, checking every range and index.
    pub fn read(msh_src: &str, blob: &[u8]) -> Result<RawMesh, String> {
        let f = LuaFile::parse(msh_src).map_err(|e| format!("the .msh isn't readable: {e}"))?;
        let t = f.table();
        let va = t
            .get_table("vertexAttr")
            .ok_or("the .msh has no `vertexAttr` table")?;
        let mut attrs = Vec::new();
        for (name, n) in va.named() {
            let what = format!("vertexAttr.{name}");
            let t = n
                .as_table()
                .ok_or_else(|| format!("{what} isn't a table"))?;
            let num_comp = field(t, &what, "numComp")?;
            let data: Vec<f32> = words(blob, t, &what)?
                .into_iter()
                .map(f32::from_bits)
                .collect();
            if num_comp == 0 || !data.len().is_multiple_of(num_comp) {
                return Err(format!(
                    "{what}: {} floats don't divide by numComp = {num_comp}",
                    data.len()
                ));
            }
            attrs.push((
                field(t, &what, "offset")?,
                RawAttr {
                    name: name.into(),
                    num_comp,
                    data,
                },
            ));
        }
        attrs.sort_by_key(|(o, _)| *o);
        let subs = t
            .get_table("subMeshes")
            .ok_or("the .msh has no `subMeshes` table")?;
        let mut submeshes = Vec::new();
        for (i, n) in subs.array().enumerate() {
            let what = format!("subMeshes[{}]", i + 1);
            let s = n
                .as_table()
                .ok_or_else(|| format!("{what} isn't a table"))?;
            let ix = s
                .get_table("indices")
                .ok_or_else(|| format!("{what} has no `indices` table"))?;
            let mut indices = Vec::new();
            for (name, n) in ix.named() {
                let what = format!("{what}.indices.{name}");
                let t = n
                    .as_table()
                    .ok_or_else(|| format!("{what} isn't a table"))?;
                indices.push((
                    field(t, &what, "offset")?,
                    (name.to_string(), words(blob, t, &what)?),
                ));
            }
            indices.sort_by_key(|(o, _)| *o);
            submeshes.push(RawSubMesh {
                indices: indices.into_iter().map(|(_, l)| l).collect(),
                extra: extras(&f, s, &["indices"], &what)?,
            });
        }
        let mesh = RawMesh {
            attrs: attrs.into_iter().map(|(_, a)| a).collect(),
            submeshes,
            extra: extras(&f, t, &["vertexAttr", "subMeshes"], "the .msh")?,
        };
        mesh.check()?;
        Ok(mesh)
    }

    /// Whether the game could make sense of it: whole triangles, lists of equal
    /// length, and no index past the end of its attribute.
    pub fn check(&self) -> Result<(), String> {
        for (i, s) in self.submeshes.iter().enumerate() {
            let what = format!("subMeshes[{}].indices", i + 1);
            let n = s
                .get("position")
                .ok_or_else(|| format!("{what} has no position list"))?
                .len();
            if !n.is_multiple_of(3) {
                return Err(format!(
                    "{what}.position has {n} entries, not a multiple of 3"
                ));
            }
            for (name, list) in &s.indices {
                if list.len() != n {
                    return Err(format!(
                        "{what}.{name} has {} entries but position has {n}",
                        list.len()
                    ));
                }
                let items = self
                    .attr(name)
                    .ok_or_else(|| format!("{what}.{name} has no vertexAttr.{name}"))?
                    .len();
                if let Some(bad) = list.iter().find(|v| **v as usize >= items) {
                    return Err(format!(
                        "{what}.{name} points at item {bad} but vertexAttr.{name} has only {items}"
                    ));
                }
            }
        }
        Ok(())
    }

    /// The `.msh` text and `.msh.blob` bytes, laid out like the game's own files:
    /// all attributes, then each sub-mesh's index lists, with no gaps.
    pub fn write(&self) -> (String, Vec<u8>) {
        let mut blob: Vec<u8> = Vec::new();
        // One `name = { ... }` block, in the shipped indentation.
        let block = |tabs: usize, name: &str, count: usize, comp: Option<usize>, offset: usize| {
            let t = "\t".repeat(tabs);
            let comp = comp.map_or(String::new(), |c| format!("{t}\tnumComp = {c},\n"));
            format!(
                "{t}{} = {{ \n{t}\tcount = {count},\n{comp}{t}\toffset = {offset},\n{t}}},\n",
                key(name)
            )
        };
        let mut attrs = Vec::new();
        for a in &self.attrs {
            let offset = blob.len();
            a.data
                .iter()
                .for_each(|v| blob.extend(v.to_bits().to_le_bytes()));
            attrs.push((
                &a.name,
                block(3, &a.name, blob.len() - offset, Some(a.num_comp), offset),
            ));
        }
        attrs.sort();
        let extra = |tabs: usize, list: &[(String, String)]| -> String {
            list.iter()
                .map(|(k, v)| format!("{}{} = {v},\n", "\t".repeat(tabs), key(k)))
                .collect()
        };
        let mut subs = String::new();
        for s in &self.submeshes {
            let mut lists = Vec::new();
            for (name, ix) in &s.indices {
                let offset = blob.len();
                ix.iter().for_each(|v| blob.extend(v.to_le_bytes()));
                lists.push((name, block(5, name, blob.len() - offset, None, offset)));
            }
            lists.sort();
            subs += "\t\t\t{ \n\t\t\t\tindices = { \n";
            lists.iter().for_each(|(_, b)| subs += b);
            subs += "\t\t\t\t},\n";
            subs += &extra(4, &s.extra);
            subs += "\t\t\t},\n";
        }
        let attrs: String = attrs.into_iter().map(|(_, b)| b).collect();
        let text = format!(
            "function data()\nreturn {{ \n\t\tsubMeshes = {{\n{subs}\t\t}},\n\t\tvertexAttr = {{ \n{attrs}\t\t}},\n{}\t}}\nend",
            extra(2, &self.extra)
        );
        (text, blob)
    }
}

/// A table key as Lua text: bare when it can be, else `["key"]`.
fn key(k: &str) -> String {
    let bare = !k.is_empty()
        && !k.starts_with(|c: char| c.is_ascii_digit())
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if bare {
        k.to_string()
    } else {
        format!("[{}]", crate::lua::quote(k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-triangle mesh: 3 positions, 1 shared normal, 3 UVs.
    pub fn triangle() -> (String, Vec<u8>) {
        let mut blob = Vec::new();
        let put_f = |b: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|f| b.extend(f.to_le_bytes()));
        put_f(&mut blob, &[0., 0., 0., 1., 0., 0., 0., 1., 0.]); // 0..36 positions
        put_f(&mut blob, &[0., 0., 1.]); // 36..48 normal
        put_f(&mut blob, &[0., 0., 1., 0., 0., 1.]); // 48..72 uv0
        for i in [0u32, 1, 2, 0, 0, 0] {
            blob.extend(i.to_le_bytes()); // 72..84 position idx, 84..96 normal idx
        }
        let src = "function data() return {
            subMeshes = { { indices = {
                position = { count = 12, offset = 72 },
                normal = { count = 12, offset = 84 },
                uv0 = { count = 12, offset = 72 } } } },
            vertexAttr = {
                position = { count = 36, numComp = 3, offset = 0 },
                normal = { count = 12, numComp = 3, offset = 36 },
                uv0 = { count = 24, numComp = 2, offset = 48 } },
        } end"
            .to_string();
        (src, blob)
    }

    #[test]
    fn loads_geometry_with_separate_index_lists() {
        let (src, blob) = triangle();
        let g = load_geometry(&src, &blob).unwrap();
        assert_eq!(g.submeshes.len(), 1);
        let s = &g.submeshes[0];
        assert_eq!(s.positions, vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]]);
        assert_eq!(s.normals, vec![[0., 0., 1.]; 3]);
        assert_eq!(s.uvs, vec![[0., 0.], [1., 0.], [0., 1.]]);
    }

    #[test]
    fn geometry_errors_name_the_field() {
        let (src, blob) = triangle();
        let e = load_geometry(&src, &blob[..50]).unwrap_err();
        assert!(e.contains("past the end of the blob"), "{e}");
        let bad = src
            .replace("{ 0u32", "")
            .replace("count = 12, offset = 84", "count = 12, offset = 36");
        let e = load_geometry(&bad, &blob).unwrap_err();
        assert!(e.contains("indices.normal points at item"), "{e}");
    }

    #[test]
    fn counts_submeshes_when_readable() {
        let src =
            "function data() return { subMeshes = { { indices = {} }, { indices = {} } } } end";
        assert_eq!(submesh_count(src), Some(2));
        assert_eq!(submesh_count("\u{1}binary junk"), None);
        assert_eq!(blob_path("msh/a.msh"), "msh/a.msh.blob");
    }

    fn two_part_mesh() -> RawMesh {
        let attr = |name: &str, num_comp, items: usize| RawAttr {
            name: name.into(),
            num_comp,
            data: (0..items * num_comp).map(|i| i as f32 * 0.25).collect(),
        };
        let part = |ix: [u32; 3]| RawSubMesh {
            indices: ["position", "uv0", "normal", "tangent", "uv1"]
                .map(|n| (n.to_string(), ix.to_vec()))
                .to_vec(),
            extra: vec![],
        };
        RawMesh {
            attrs: vec![
                attr("position", 3, 4),
                attr("uv0", 2, 4),
                attr("normal", 3, 4),
                attr("tangent", 4, 4),
                attr("uv1", 2, 4),
            ],
            submeshes: vec![part([0, 1, 2]), part([2, 1, 3])],
            extra: vec![("note".into(), "{ 1, \"two\" }".into())],
        }
    }

    #[test]
    fn raw_mesh_survives_writing_and_reading() {
        let m = two_part_mesh();
        let (src, blob) = m.write();
        assert_eq!(RawMesh::read(&src, &blob).unwrap(), m);
        // The preview's reader agrees.
        let g = load_geometry(&src, &blob).unwrap();
        assert_eq!(g.submeshes[1].positions[2], [2.25, 2.5, 2.75]);
        assert_eq!(g.submeshes[1].uvs[0], [1.0, 1.25]);
        // No gaps: the blob ends where the last list does.
        assert_eq!(blob.len(), 4 * (4 * (3 + 2 + 3 + 4 + 2) + 2 * 5 * 3));
    }

    #[test]
    fn raw_mesh_refuses_bad_indices() {
        let mut m = two_part_mesh();
        m.submeshes[1].get_mut("uv0").unwrap()[0] = 9;
        let (src, blob) = m.write();
        let e = RawMesh::read(&src, &blob).unwrap_err();
        assert!(
            e.contains("subMeshes[2].indices.uv0 points at item 9"),
            "{e}"
        );
    }

    /// Set `TPF3_MESH_DIR` to a folder of the game's own (unpacked) meshes to check
    /// that each comes out byte for byte the same.
    #[test]
    fn game_meshes_round_trip_exactly() {
        fn visit(dir: &std::path::Path, n: &mut usize) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    visit(&p, n);
                } else if p.extension().is_some_and(|x| x == "msh") {
                    let src = std::fs::read_to_string(&p).unwrap();
                    let blob = std::fs::read(blob_path(&p.to_string_lossy())).unwrap();
                    let (s, b) = RawMesh::read(&src, &blob).unwrap().write();
                    assert!(b == blob, "{}: blob differs", p.display());
                    assert_eq!(s, src.replace("\r\n", "\n"), "{}", p.display());
                    *n += 1;
                }
            }
        }
        let Some(dir) = std::env::var_os("TPF3_MESH_DIR") else {
            return;
        };
        let mut n = 0;
        visit(dir.as_ref(), &mut n);
        assert!(n > 0, "no .msh files there");
    }
}
