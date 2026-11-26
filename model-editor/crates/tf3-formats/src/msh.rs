//! `.msh` mesh index files.
//!
//! A mesh is a small text index (`.msh`) next to a binary blob (`.msh.blob`). The
//! TF3 binary layout isn't documented, so for now we only check that both files
//! exist and, when the index is a readable Lua table, count its sub-meshes so the
//! validator can compare that with the number of materials the `.mdl` lists.
//! Repaints never change meshes, so nothing here writes them.

use crate::lua::LuaFile;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_submeshes_when_readable() {
        let src =
            "function data() return { subMeshes = { { indices = {} }, { indices = {} } } } end";
        assert_eq!(submesh_count(src), Some(2));
        assert_eq!(submesh_count("\u{1}binary junk"), None);
        assert_eq!(blob_path("msh/a.msh"), "msh/a.msh.blob");
    }
}
