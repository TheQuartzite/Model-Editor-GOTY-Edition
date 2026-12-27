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

/// A node that draws something, with its place in the model.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedNode {
    pub lod: usize,
    pub node_path: String,
    pub mesh: String,
    pub materials: Vec<String>,
    /// Model-space transform (parent × child × …), column-major 4×4 like `transf`.
    pub world: [f64; 16],
    /// Set when a `transf` was there but couldn't be read (maths, a helper call);
    /// identity was used instead.
    pub unreadable_transf: bool,
    /// Index of this node in [`Mdl::nodes`] for the same LOD.
    pub node: usize,
}

/// Any node of one LOD (with or without a mesh), for animation.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeInfo {
    pub node_path: String,
    /// Index of the parent in the same list; `None` for the LOD's root node.
    pub parent: Option<usize>,
    /// The node's own `transf` (identity if unreadable).
    pub local: [f64; 16],
    /// `animations = { event = {...} }` on this node, in file order.
    pub animations: Vec<(String, crate::anim::AnimSource)>,
}

pub const IDENTITY: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// `a × b` for column-major 4×4 matrices.
pub fn mat_mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut o = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}

/// A mesh as a node draws it: a plain one, or one that bends with bones.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    pub lod: usize,
    pub mesh: String,
    pub materials: Vec<String>,
    pub skinned: bool,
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

    /// `version = 2` marks the TPF3 format. TPF2 models have no version.
    pub fn version(&self) -> Option<f64> {
        self.table().get_number("version")
    }

    pub fn is_tpf3(&self) -> bool {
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

    /// Every mesh that is drawn, once for each time it is, skinned ones included.
    pub fn drawn(&self) -> Vec<Drawn> {
        let mut out = Vec::new();
        self.walk(|lod, _, node| {
            for (mesh, materials, skinned) in [
                ("mesh", "materials", false),
                ("skin", "skinMaterials", true),
            ] {
                if let Some(m) = node.get_str(mesh).filter(|m| !m.is_empty()) {
                    out.push(Drawn {
                        lod,
                        mesh: m.to_string(),
                        materials: (node.get_table(materials).into_iter())
                            .flat_map(|t| t.array())
                            .map(|n| n.as_str().unwrap_or("").to_string())
                            .collect(),
                        skinned,
                    });
                }
            }
        });
        out
    }

    /// Visit every node in every LOD: (lod index, node path, node table).
    pub(crate) fn walk<'a>(&'a self, mut f: impl FnMut(usize, &str, &'a Table)) {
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

    /// Every node in `lod` that has a mesh, with its model-space transform.
    /// `transf` is a column-major 4×4 (translation in elements 13–15) and a
    /// node's transform is its parent's times its own.
    pub fn placed_nodes(&self, lod: usize) -> Vec<PlacedNode> {
        self.walk_lod(lod).1
    }

    /// Every node of one LOD, parents before children.
    pub fn nodes(&self, lod: usize) -> Vec<NodeInfo> {
        self.walk_lod(lod).0
    }

    fn walk_lod(&self, lod: usize) -> (Vec<NodeInfo>, Vec<PlacedNode>) {
        struct W {
            lod: usize,
            nodes: Vec<NodeInfo>,
            placed: Vec<PlacedNode>,
        }
        fn visit(
            w: &mut W,
            prefix: &str,
            i: usize,
            node: &Table,
            parent: Option<usize>,
            parent_world: &[f64; 16],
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
            let (local, unreadable) = match node.get("transf") {
                None => (IDENTITY, false),
                Some(t) => match t
                    .as_table()
                    .map(|t| t.array().map(Node::as_number).collect::<Option<Vec<f64>>>())
                {
                    Some(Some(v)) if v.len() == 16 => (v.try_into().unwrap(), false),
                    _ => (IDENTITY, true),
                },
            };
            let world = mat_mul(parent_world, &local);
            let index = w.nodes.len();
            w.nodes.push(NodeInfo {
                node_path: path.clone(),
                parent,
                local,
                animations: crate::anim::node_animations(node),
            });
            if let Some(mesh) = node.get_str("mesh") {
                w.placed.push(PlacedNode {
                    lod: w.lod,
                    node_path: path.clone(),
                    mesh: mesh.to_string(),
                    materials: node
                        .get_table("materials")
                        .map(|m| {
                            m.array()
                                .map(|n| n.as_str().unwrap_or("").to_string())
                                .collect()
                        })
                        .unwrap_or_default(),
                    world,
                    unreadable_transf: unreadable,
                    node: index,
                });
            }
            if let Some(children) = node.get_table("children") {
                for (ci, c) in children.array().enumerate() {
                    if let Some(c) = c.as_table() {
                        visit(w, &path, ci, c, Some(index), &world);
                    }
                }
            }
        }
        let mut w = W {
            lod,
            nodes: Vec::new(),
            placed: Vec::new(),
        };
        if let Some((_, t)) = self.lod_tables().into_iter().nth(lod) {
            if let Some(node) = t.get_table("node") {
                visit(&mut w, "", 0, node, None, &IDENTITY);
            }
        }
        (w.nodes, w.placed)
    }

    pub fn bounding_box(&self) -> Option<([f64; 3], [f64; 3])> {
        let b = self.table().get_table("boundingInfo")?;
        let read = |k: &str| -> Option<[f64; 3]> {
            let v: Vec<f64> = b
                .get_table(k)?
                .array()
                .map(Node::as_number)
                .collect::<Option<_>>()?;
            v.try_into().ok()
        };
        Some((read("bbMin")?, read("bbMax")?))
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
        assert!(m.is_tpf3());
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
    fn places_nodes_with_parent_transforms() {
        let src = BUS.replace(
            "name = \"root\",",
            "name = \"root\", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 10,0,0,1 },",
        ).replace(
            "materials = { \"::/shared/wheel.mtl\" } }",
            "materials = { \"::/shared/wheel.mtl\" }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,2,0.5,1 } }",
        );
        let m = Mdl::parse(src).unwrap();
        let n = m.placed_nodes(0);
        assert_eq!(n.len(), 2);
        assert_eq!(n[0].node_path, "root/body");
        assert_eq!(&n[0].world[12..15], &[10.0, 0.0, 0.0]);
        assert_eq!(&n[1].world[12..15], &[10.0, 2.0, 0.5]);
        assert_eq!(n[1].materials, vec!["::/shared/wheel.mtl"]);
        assert_eq!(m.placed_nodes(1).len(), 1);
        assert!(m.placed_nodes(5).is_empty());
        assert_eq!(m.bounding_box(), Some(([-6.0, -1.3, 0.0], [6.0, 1.3, 3.2])));
        // Rotation 90° about Z, then a child offset along X lands on Y.
        let rot = [
            0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let mut tr = IDENTITY;
        tr[12] = 3.0;
        let w = mat_mul(&rot, &tr);
        assert!((w[13] - 3.0).abs() < 1e-9 && w[12].abs() < 1e-9);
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
