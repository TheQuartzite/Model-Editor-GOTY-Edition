//! `.msh` mesh index files.
//!
//! A mesh is a small text index (`.msh`) next to a binary blob (`.msh.blob`).
//! Repaints never change meshes, so nothing here writes them.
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
    // `uv0` in every TF3 file seen; the others are a guess for converted meshes.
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
}
