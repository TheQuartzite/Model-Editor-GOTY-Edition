//! What each LOD of a model costs to draw: draw calls and triangles.
//!
//! The counting follows the TPF3 wiki's Best Practices page. Every different pair of
//! a mesh part and a material is one draw call, however often the model repeats it.
//! Skinned meshes and materials with `sorted = true` take one each time. The wiki
//! itself calls the sum a rough one, and so is this.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use crate::lua::{LuaFile, Node};
use crate::mdl::Mdl;
use crate::mtl::Mtl;

/// The guidelines: some of the game's largest vehicles have up to this many.
pub const MAX_TRIANGLES: usize = 100_000;
/// The wiki wants "a low single digit number" of draw calls in the later LODs, and
/// one in the last.
pub const FEW_DRAW_CALLS: usize = 3;
/// The wiki finds 1,000 triangles realistic for the last LOD of most models. Only
/// a model well over that is worth a remark.
pub const FEW_TRIANGLES: usize = 2_000;
/// Metres. The wiki's rule of thumb for the reach of a vehicle's lights.
pub const MAX_LIGHT_REACH: f64 = 32.0;

/// What one LOD takes to draw.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LodCost {
    pub draw_calls: usize,
    pub triangles: usize,
    /// Draw calls of materials with `sorted = true`.
    pub sorted: usize,
    /// Meshes that couldn't be read, so their triangles are missing above.
    pub unread: usize,
}

/// Meshes and materials read already. Models of a mod share most of them.
#[derive(Default)]
pub struct Cache {
    /// Mesh file → triangles of each of its parts.
    meshes: HashMap<PathBuf, Option<Vec<usize>>>,
    /// Material file → whether it is sorted.
    sorted: HashMap<PathBuf, bool>,
}

/// Triangles of each part of a mesh, from the `.msh` alone.
fn part_triangles(msh: &str) -> Option<Vec<usize>> {
    let f = LuaFile::parse(msh).ok()?;
    let subs = f.table().get_table("subMeshes")?;
    subs.array()
        .map(|s| {
            let position = (s.as_table()?.get_table("indices")?).get_table("position")?;
            // Bytes: three corners of four bytes each.
            Some(position.get_number("count")? as usize / 12)
        })
        .collect()
}

/// `alpha_test.sorted`: drawn in order of distance.
fn is_sorted(mtl: &Mtl) -> bool {
    crate::material::value(mtl, "alpha_test", "sorted")
        .is_some_and(|n| matches!(n.value, crate::lua::Value::Bool(true)))
}

impl Cache {
    fn mesh(&mut self, file: &Path) -> Option<&Vec<usize>> {
        self.meshes
            .entry(file.to_path_buf())
            .or_insert_with(|| part_triangles(&fs::read_to_string(file).ok()?))
            .as_ref()
    }

    fn sorted(&mut self, file: &Path) -> bool {
        *self.sorted.entry(file.to_path_buf()).or_insert_with(|| {
            fs::read_to_string(file)
                .ok()
                .and_then(|t| Mtl::parse(t).ok())
                .is_some_and(|m| is_sorted(&m))
        })
    }
}

/// The cost of every LOD of `mdl`. `find` gives the file that a path written in the
/// model stands for.
pub fn costs(
    mdl: &Mdl,
    cache: &mut Cache,
    mut find: impl FnMut(&str) -> Option<PathBuf>,
) -> Vec<LodCost> {
    let mut out = vec![LodCost::default(); mdl.lods().len()];
    // (LOD, mesh, part, material)
    let mut shared: BTreeSet<(usize, PathBuf, usize, PathBuf)> = BTreeSet::new();
    for d in mdl.drawn() {
        let cost = &mut out[d.lod];
        let mesh = find(&d.mesh);
        let parts = mesh.as_deref().and_then(|f| cache.mesh(f)).cloned();
        if parts.is_none() {
            cost.unread += 1;
        }
        // Without the mesh, the materials say how many parts it has.
        let n = parts.as_ref().map_or(d.materials.len(), Vec::len);
        cost.triangles += parts.iter().flatten().sum::<usize>();
        let mesh = mesh.unwrap_or_else(|| PathBuf::from(&d.mesh));
        for part in 0..n {
            let written = d.materials.get(part).map(String::as_str).unwrap_or("");
            let file = find(written);
            let sorted = file.as_deref().is_some_and(|f| cache.sorted(f));
            let material = file.unwrap_or_else(|| PathBuf::from(written));
            let each_time = d.skinned || sorted;
            if each_time || shared.insert((d.lod, mesh.clone(), part, material)) {
                cost.draw_calls += 1;
                cost.sorted += usize::from(sorted);
            }
        }
    }
    out
}

/// How many of the model's lights reach further than [`MAX_LIGHT_REACH`].
pub fn long_lights(mdl: &Mdl) -> usize {
    let Some(list) = (mdl.table().get_table("metadata"))
        .and_then(|m| m.get_table("lightSourceList"))
        .and_then(|l| l.get_table("lights"))
    else {
        return 0;
    };
    list.array()
        .filter_map(Node::as_table)
        .filter(|l| {
            l.get_number("radius")
                .is_some_and(|r| r > MAX_LIGHT_REACH + 0.01)
        })
        .count()
}

/// 12345 → "12,345".
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// "1 draw call", "12 draw calls".
pub fn draw_calls(n: usize) -> String {
    format!(
        "{} draw call{}",
        thousands(n),
        if n == 1 { "" } else { "s" }
    )
}

/// What the wiki would have done differently, one remark each. Empty if the model
/// keeps to it.
pub fn remarks(costs: &[LodCost], long_lights: usize) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(first) = costs.first().filter(|c| c.triangles > MAX_TRIANGLES) {
        out.push(format!(
            "LOD 0 has {} triangles, and the game's largest vehicles have {}",
            thousands(first.triangles),
            thousands(MAX_TRIANGLES)
        ));
    }
    if let [one] = costs {
        if one.draw_calls > FEW_DRAW_CALLS || one.triangles > FEW_TRIANGLES {
            out.push(format!(
                "with only one LOD, it takes {} and {} triangles at any distance (a far LOD could do with 1 and 1,000)",
                draw_calls(one.draw_calls),
                thousands(one.triangles)
            ));
        }
    } else if let [.., last] = costs {
        let many = last.draw_calls > FEW_DRAW_CALLS;
        let heavy = last.triangles > FEW_TRIANGLES;
        let mut has = Vec::new();
        if many {
            has.push(format!("{} (aim for 1)", draw_calls(last.draw_calls)));
        }
        if heavy {
            has.push(format!(
                "{} triangles (aim for 1,000)",
                thousands(last.triangles)
            ));
        }
        if !has.is_empty() {
            out.push(format!(
                "LOD {}, the farthest, has {}",
                costs.len() - 1,
                has.join(" and ")
            ));
        }
    }
    for (i, pair) in costs.windows(2).enumerate() {
        let (near, far) = (pair[0], pair[1]);
        let known = near.unread == 0 && far.unread == 0;
        if known && far.triangles > FEW_TRIANGLES && far.triangles * 2 > near.triangles {
            out.push(format!(
                "LOD {} has more than half the triangles of LOD {i} (aim for a quarter)",
                i + 1
            ));
        }
    }
    let sorted: Vec<String> = (costs.iter().enumerate().skip(1))
        .filter(|(_, c)| c.sorted > 0)
        .map(|(i, _)| i.to_string())
        .collect();
    if !sorted.is_empty() {
        out.push(format!(
            "LOD {} still has sorted materials, which only pay off in LOD 0",
            sorted.join(" and ")
        ));
    }
    if long_lights > 0 {
        let (s, verb) = if long_lights == 1 {
            ("", "es")
        } else {
            ("s", "")
        };
        out.push(format!(
            "{long_lights} light{s} reach{verb} further than {MAX_LIGHT_REACH} m"
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(dir: &Path) {
        let msh = |parts: &[usize]| {
            let subs: String = parts
                .iter()
                .map(|t| {
                    format!(
                        "{{ indices = {{ position = {{ count = {}, offset = 0 }} }} }},",
                        t * 12
                    )
                })
                .collect();
            format!("function data() return {{ subMeshes = {{ {subs} }} }} end")
        };
        fs::write(dir.join("body.msh"), msh(&[100, 20])).unwrap();
        fs::write(dir.join("wheel.msh"), msh(&[10])).unwrap();
        let mtl = |sorted: bool| {
            format!("function data() return {{ type = \"PHYS_TRANSPARENT\", params = {{ alpha_test = {{ fragmentProperties = {{ {{ sorted = {sorted} }} }} }} }} }} end")
        };
        fs::write(dir.join("paint.mtl"), mtl(false)).unwrap();
        fs::write(dir.join("glass.mtl"), mtl(true)).unwrap();
    }

    fn cost(nodes: &str) -> LodCost {
        let d = tempfile::tempdir().unwrap();
        files(d.path());
        let src = format!("function data() return {{ version = 2, lods = {{ {{ node = {{ name = \"root\", children = {{ {nodes} }} }} }} }} }} end");
        let mdl = Mdl::parse(src).unwrap();
        let find = |p: &str| Some(d.path().join(p)).filter(|f| f.is_file());
        costs(&mdl, &mut Cache::default(), find)[0]
    }

    const WHEEL: &str = r#"{ mesh = "wheel.msh", materials = { "paint.mtl" } },"#;

    #[test]
    fn copies_of_a_mesh_with_the_same_material_are_one_draw_call() {
        let c = cost(&WHEEL.repeat(4));
        assert_eq!((c.draw_calls, c.triangles), (1, 40));
        // Each part of a mesh is one of its own, and so is another material.
        let c = cost(
            r#"{ mesh = "body.msh", materials = { "paint.mtl", "paint.mtl" } },
               { mesh = "wheel.msh", materials = { "paint.mtl" } },
               { mesh = "wheel.msh", materials = { "other.mtl" } },"#,
        );
        assert_eq!((c.draw_calls, c.triangles, c.unread), (4, 140, 0));
    }

    #[test]
    fn sorted_and_skinned_copies_count_each_time() {
        let c = cost(&WHEEL.replace("paint", "glass").repeat(3));
        assert_eq!((c.draw_calls, c.sorted), (3, 3));
        let c = cost(&r#"{ skin = "wheel.msh", skinMaterials = { "paint.mtl" } },"#.repeat(3));
        assert_eq!((c.draw_calls, c.sorted, c.triangles), (3, 0, 30));
    }

    #[test]
    fn a_missing_mesh_still_counts_its_materials() {
        let c = cost(r#"{ mesh = "gone.msh", materials = { "paint.mtl", "glass.mtl" } },"#);
        assert_eq!((c.draw_calls, c.triangles, c.unread), (2, 0, 1));
    }

    fn lod(draw_calls: usize, triangles: usize) -> LodCost {
        LodCost {
            draw_calls,
            triangles,
            ..Default::default()
        }
    }

    #[test]
    fn a_model_by_the_book_gets_no_remarks() {
        let good = [lod(30, 40_000), lod(6, 9_000), lod(1, 900)];
        assert_eq!(remarks(&good, 0), Vec::<String>::new());
        assert!(remarks(&[], 0).is_empty());
    }

    #[test]
    fn remarks_name_the_lod_and_the_aim() {
        let mut far = lod(12, 9_000);
        far.sorted = 2;
        let r = remarks(&[lod(30, 120_000), lod(12, 10_000), far], 1);
        assert_eq!(
            r,
            [
                "LOD 0 has 120,000 triangles, and the game's largest vehicles have 100,000",
                "LOD 2, the farthest, has 12 draw calls (aim for 1) and 9,000 triangles (aim for 1,000)",
                "LOD 2 has more than half the triangles of LOD 1 (aim for a quarter)",
                "LOD 2 still has sorted materials, which only pay off in LOD 0",
                "1 light reaches further than 32 m",
            ]
        );
        assert_eq!(
            remarks(&[lod(9, 500)], 0),
            ["with only one LOD, it takes 9 draw calls and 500 triangles at any distance (a far LOD could do with 1 and 1,000)"]
        );
    }
}
