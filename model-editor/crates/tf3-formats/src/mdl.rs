//! `.mdl` model files: LODs, the mesh and materials each node uses, and metadata.

use crate::lua::{Edits, LuaFile, Node, ParseError, Span, Table};

#[derive(Debug, Clone)]
pub struct Mdl {
    pub file: LuaFile,
}

/// One material slot on a node.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialRef {
    /// LOD number, starting at 0.
    pub lod: usize,
    /// Node names from the LOD root down, joined with `/`.
    pub node_path: String,
    /// Slot number within the node's `materials` list, starting at 0.
    pub slot: usize,
    pub path: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeshRef {
    pub lod: usize,
    pub node_path: String,
    pub path: String,
    pub span: Span,
    /// How many material slots the node lists next to this mesh.
    pub material_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lod {
    pub index: usize,
    pub visible_from: Option<f64>,
    pub visible_to: Option<f64>,
    pub span: Span,
}

impl Mdl {
    pub fn parse(src: impl Into<String>) -> Result<Self, ParseError> {
        Ok(Mdl {
            file: LuaFile::parse(src)?,
        })
    }

    pub fn table(&self) -> &Table {
        self.file.table()
    }

    /// `version = 2` marks the TF3 format. TF2 models have no version.
    pub fn version(&self) -> Option<f64> {
        self.table().get_number("version")
    }

    pub fn is_tf3(&self) -> bool {
        self.version() == Some(2.0)
    }

    fn lod_tables(&self) -> Vec<(&Node, &Table)> {
        self.table()
            .get_table("lods")
            .map(|t| {
                t.array()
                    .filter_map(|n| n.as_table().map(|t| (n, t)))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn lods(&self) -> Vec<Lod> {
        self.lod_tables()
            .into_iter()
            .enumerate()
            .map(|(index, (node, t))| Lod {
                index,
                visible_from: t.get_number("visibleFrom"),
                visible_to: t.get_number("visibleTo"),
                span: node.span,
            })
            .collect()
    }

    pub fn material_refs(&self) -> Vec<MaterialRef> {
        let mut out = Vec::new();
        self.walk(|lod, path, node| {
            if let Some(mats) = node.get_table("materials") {
                for (slot, m) in mats.array().enumerate() {
                    if let Some(s) = m.as_str() {
                        out.push(MaterialRef {
                            lod,
                            node_path: path.to_string(),
                            slot,
                            path: s.to_string(),
                            span: m.span,
                        });
                    }
                }
            }
        });
        out
    }

    pub fn mesh_refs(&self) -> Vec<MeshRef> {
        let mut out = Vec::new();
        self.walk(|lod, path, node| {
            if let Some(m) = node.get("mesh") {
                if let Some(s) = m.as_str() {
                    let material_count =
                        node.get_table("materials").map_or(0, |t| t.array().count());
                    out.push(MeshRef {
                        lod,
                        node_path: path.to_string(),
                        path: s.to_string(),
                        span: m.span,
                        material_count,
                    });
                }
            }
        });
        out
    }

    /// Visit every node in every LOD: (lod index, node path, node table).
    fn walk<'a>(&'a self, mut f: impl FnMut(usize, &str, &'a Table)) {
        fn visit<'a>(
            lod: usize,
            prefix: &str,
            i: usize,
            node: &'a Table,
            f: &mut impl FnMut(usize, &str, &'a Table),
        ) {
            let name = node
                .get_str("name")
                .map(str::to_string)
                .unwrap_or_else(|| format!("#{}", i + 1));
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            f(lod, &path, node);
            if let Some(children) = node.get_table("children") {
                for (ci, c) in children.array().enumerate() {
                    if let Some(c) = c.as_table() {
                        visit(lod, &path, ci, c, f);
                    }
                }
            }
        }
        for (lod, (_, t)) in self.lod_tables().into_iter().enumerate() {
            if let Some(node) = t.get_table("node") {
                visit(lod, "", 0, node, &mut f);
            }
        }
    }

    /// The node holding `metadata.description.name`, for editing.
    pub fn name_node(&self) -> Option<&crate::lua::Node> {
        self.description()?.get("name")
    }

    /// The nodes holding `metadata.availability.yearFrom` / `yearTo`, for editing.
    pub fn availability_nodes(&self) -> (Option<&crate::lua::Node>, Option<&crate::lua::Node>) {
        let a = self
            .table()
            .get_table("metadata")
            .and_then(|m| m.get_table("availability"));
        (
            a.and_then(|a| a.get("yearFrom")),
            a.and_then(|a| a.get("yearTo")),
        )
    }

    fn description(&self) -> Option<&Table> {
        self.table().get_table("metadata")?.get_table("description")
    }

    /// The display name, usually a translation key such as `VEHICLE_BR218_NAME`.
    pub fn name(&self) -> Option<&str> {
        self.description()?.get("name")?.as_text()
    }

    pub fn availability(&self) -> (Option<f64>, Option<f64>) {
        let a = self
            .table()
            .get_table("metadata")
            .and_then(|m| m.get_table("availability"));
        (
            a.and_then(|a| a.get_number("yearFrom")),
            a.and_then(|a| a.get_number("yearTo")),
        )
    }

    /// Rewrite every material reference with `f`. Returns the new file text.
    /// References for which `f` returns `None` are left exactly as they were.
    pub fn rewrite_materials(
        &self,
        mut f: impl FnMut(&MaterialRef) -> Option<String>,
    ) -> Result<String, ParseError> {
        let mut edits = Edits::new();
        for m in self.material_refs() {
            if let Some(new) = f(&m) {
                edits.replace_string(m.span, &new);
            }
        }
        edits.apply(&self.file.src)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const BUS: &str = r#"function data()
return {
	version = 2,
	boundingInfo = { bbMax = { 6, 1.3, 3.2 }, bbMin = { -6, -1.3, 0 } },
	lods = {
		{
			node = {
				name = "root",
				children = {
					{ name = "body", mesh = "msh/body_lod0.msh", materials = { "mat/body.mtl", "mat/glass.mtl" }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1 } },
					{ name = "wheels", mesh = "::/shared/wheel_lod0.msh", materials = { "::/shared/wheel.mtl" } },
				},
			},
			visibleFrom = 0, visibleTo = 400,
		},
		{
			node = { name = "body", mesh = "msh/body_lod1.msh", materials = { "mat/body.mtl", "mat/glass.mtl" } },
			visibleFrom = 400, visibleTo = 2000,
		},
	},
	metadata = {
		description = { name = _("VEHICLE_BUS_NAME"), description = _("VEHICLE_BUS_DESC") },
		availability = { yearFrom = 1995, yearTo = 0 },
	},
}
end
"#;

    #[test]
    fn reads_lods_meshes_and_materials() {
        let m = Mdl::parse(BUS).unwrap();
        assert!(m.is_tf3());
        let lods = m.lods();
        assert_eq!(lods.len(), 2);
        assert_eq!(lods[1].visible_to, Some(2000.0));
        let meshes = m.mesh_refs();
        assert_eq!(
            meshes.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
            [
                "msh/body_lod0.msh",
                "::/shared/wheel_lod0.msh",
                "msh/body_lod1.msh"
            ]
        );
        assert_eq!(meshes[0].node_path, "root/body");
        assert_eq!(meshes[0].material_count, 2);
        let mats = m.material_refs();
        assert_eq!(mats.len(), 5);
        assert_eq!(
            (mats[4].lod, mats[4].slot, mats[4].path.as_str()),
            (1, 1, "mat/glass.mtl")
        );
        assert_eq!(m.name(), Some("VEHICLE_BUS_NAME"));
        assert_eq!(m.availability(), (Some(1995.0), Some(0.0)));
    }

    #[test]
    fn rewrites_materials_in_every_lod() {
        let m = Mdl::parse(BUS).unwrap();
        let out = m
            .rewrite_materials(|r| {
                (r.path == "mat/body.mtl").then(|| "mat/body_red.mtl".to_string())
            })
            .unwrap();
        assert_eq!(out.matches("mat/body_red.mtl").count(), 2);
        assert_eq!(out.matches("mat/glass.mtl").count(), 2);
        assert_eq!(out.replace("mat/body_red.mtl", "mat/body.mtl"), BUS);
    }
}
