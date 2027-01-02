//! Shrinking a model's UVs: it must look the same afterwards, on smaller textures.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use image::{Rgba, RgbaImage};
use tpf3_formats::fileops;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::msh::{blob_path, RawAttr, RawMesh, RawSubMesh};
use tpf3_formats::mtl::Mtl;
use tpf3_formats::scene::{find_ref, ModelLocation};
use tpf3_formats::shrink::Survey;
use tpf3_formats::texture::{self, encode_tga};
use tpf3_formats::workspace::Workspace;

const MAPS: [&str; 5] = [
    "map_albedo",
    "map_albedo_opacity",
    "map_normal",
    "map_metal_gloss_ao",
    "map_cblend_dirt_rust",
];

/// What the middle of every drawn triangle shows, per texture: (triangle, map, colour).
/// Alpha only counts where the material uses it, and blue not in a normal map.
fn look(ws: &Workspace, file: &Path) -> Vec<(String, &'static str, [u8; 4])> {
    let mdl = Mdl::parse(fs::read_to_string(file).unwrap()).unwrap();
    let loc = ModelLocation::find(ws, file);
    let mut images: BTreeMap<PathBuf, texture::Rgba> = BTreeMap::new();
    let mut out = Vec::new();
    for (di, d) in mdl.drawn().into_iter().enumerate() {
        let msh = find_ref(ws, file, loc.at.as_ref(), &d.mesh).unwrap();
        let raw = RawMesh::read(
            &fs::read_to_string(&msh).unwrap(),
            &fs::read(blob_path(msh.to_str().unwrap())).unwrap(),
        )
        .unwrap();
        for (si, s) in raw.submeshes.iter().enumerate() {
            let mtl = find_ref(ws, file, loc.at.as_ref(), &d.materials[si]).unwrap();
            let m = Mtl::parse(fs::read_to_string(&mtl).unwrap()).unwrap();
            let at = ws.resolve_file(&mtl).unwrap();
            let (Some(uv), Some(ix)) = (raw.attr("uv0"), s.get("uv0")) else {
                continue;
            };
            for t in m.textures() {
                let Some(map) = MAPS.iter().find(|x| **x == t.map) else {
                    continue;
                };
                let tex = find_ref(ws, &mtl, Some(&at), &t.path).unwrap();
                let img = images
                    .entry(tex.clone())
                    .or_insert_with(|| texture::load(&tex).unwrap().0);
                for (ti, c) in ix.as_chunks::<3>().0.iter().enumerate() {
                    let mid = [0, 1]
                        .map(|k| c.iter().map(|i| uv.data[*i as usize * 2 + k]).sum::<f32>() / 3.0);
                    let px = |v: f32, n: u32| ((v.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
                    let (x, y) = (px(mid[0], img.width), px(mid[1], img.height));
                    let i = (y * img.width + x) as usize * 4;
                    let mut p: [u8; 4] = img.pixels[i..i + 4].try_into().unwrap();
                    match *map {
                        "map_albedo" | "map_metal_gloss_ao" => p[3] = 255,
                        "map_normal" => (p[2], p[3]) = (0, 0),
                        _ => {}
                    }
                    out.push((format!("{di}.{si}.{ti}"), *map, p));
                }
            }
        }
    }
    out
}

/// How many of the spots differ by more than `by`.
fn differing(
    a: &[(String, &'static str, [u8; 4])],
    b: &[(String, &'static str, [u8; 4])],
    by: u8,
) -> usize {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .filter(|(a, b)| {
            assert_eq!((&a.0, a.1), (&b.0, b.1));
            a.2.iter().zip(b.2).any(|(x, y)| x.abs_diff(y) > by)
        })
        .count()
}

/// Flat triangles with the given UVs, one sub-mesh for each list.
fn mesh(parts: &[&[[[f32; 2]; 3]]]) -> RawMesh {
    let mut m = RawMesh {
        attrs: vec![RawAttr::new("position", 3), RawAttr::new("uv0", 2)],
        ..Default::default()
    };
    for p in parts {
        let mut s = RawSubMesh {
            indices: vec![("position".into(), vec![]), ("uv0".into(), vec![])],
            extra: vec![],
        };
        for uv in p.iter().flatten() {
            let a = m.attrs[0].push(&[uv[0], uv[1], 0.0]);
            let b = m.attrs[1].push(uv);
            s.indices[0].1.push(a);
            s.indices[1].1.push(b);
        }
        m.submeshes.push(s);
    }
    m
}

fn square(x: f32, y: f32, side: f32) -> [[[f32; 2]; 3]; 2] {
    let (a, b) = (x + side, y + side);
    [[[x, y], [a, y], [a, b]], [[x, y], [a, b], [x, b]]]
}

fn material(kind: &str, maps: &[(&str, &str)]) -> String {
    let maps: String = maps
        .iter()
        .map(|(m, f)| {
            format!(
                "{m} = {{ fragmentSamplers = {{ tex = {{ fileName = \"{f}\", wrapS = \"REPEAT\", wrapT = \"REPEAT\" }} }} }},\n"
            )
        })
        .collect();
    format!("function data() return {{ params = {{ {maps} }}, type = \"{kind}\" }} end")
}

/// Tiles of 32 pixels, each of its own colour.
fn tiles(side: u32, tint: u8) -> RgbaImage {
    RgbaImage::from_fn(side, side, |x, y| {
        Rgba([(x / 32 * 31) as u8, (y / 32 * 31) as u8, tint, 255])
    })
}

fn write(p: PathBuf, b: impl AsRef<[u8]>) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, b).unwrap();
}

fn tga(i: &RgbaImage) -> Vec<u8> {
    encode_tga(&texture::Rgba {
        width: i.width(),
        height: i.height(),
        pixels: i.as_raw().clone(),
    })
}

/// A model in mod `mine` with a body of its own, a piece from mod `donor`, and a floor
/// whose texture repeats.
fn spliced(root: &Path) -> (Workspace, PathBuf) {
    for id in ["mine", "donor"] {
        write(
            root.join(id).join("mod.json"),
            format!("{{ \"modId\": \"{id}\" }}"),
        );
    }
    let mine = root.join("mine/content/v");
    let donor = root.join("donor/content/d");
    write(mine.join("mat/tex/a_alb.tga"), tga(&tiles(256, 10)));
    // Half the size, as such maps often are.
    write(mine.join("mat/tex/a_mga.tga"), tga(&tiles(128, 20)));
    write(donor.join("mat/tex/b_alb.tga"), tga(&tiles(256, 200)));
    write(
        mine.join("mat/a.mtl"),
        material(
            "PHYSICAL",
            &[
                ("map_albedo", "tex/a_alb.tga"),
                ("map_metal_gloss_ao", "tex/a_mga.tga"),
            ],
        ),
    );
    write(
        donor.join("mat/b.mtl"),
        material("PHYSICAL", &[("map_albedo", "tex/b_alb.tga")]),
    );
    let put = |name: &str, m: RawMesh| {
        let (t, b) = m.write();
        write(mine.join(format!("msh/{name}.msh")), t);
        write(mine.join(format!("msh/{name}.msh.blob")), b);
    };
    put(
        "body",
        mesh(&[
            &square(0.135, 0.135, 0.1),
            // Two tiles along, as a mirrored side may be.
            &square(-1.24, 2.26, 0.09),
        ]),
    );
    put("floor", mesh(&[&square(0.0, 0.0, 4.0)]));
    let file = mine.join("car.mdl");
    write(
        file.clone(),
        r#"function data() return { version = 2, lods = { { node = { name = "RootNode", children = {
            { name = "body", mesh = "msh/body.msh", materials = { "mat/a.mtl", "donor::/d/mat/b.mtl" } },
            { name = "again", mesh = "msh/body.msh", materials = { "mat/a.mtl", "donor::/d/mat/b.mtl" } },
            { name = "floor", mesh = "msh/floor.msh", materials = { "mat/a.mtl" } },
        } }, visibleFrom = 0, visibleTo = 100 } } } end"#,
    );
    let mut ws = Workspace::new(root.join("mine"));
    ws.add_mods_dir(root);
    (ws, file)
}

#[test]
fn a_spliced_model_looks_the_same_on_one_small_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let (ws, file) = spliced(dir.path());
    let before = look(&ws, &file);
    let text = fs::read_to_string(&file).unwrap();

    let s = Survey::of(&ws, &file).unwrap();
    assert_eq!(s.sources.len(), 2);
    assert!(s.sources.iter().all(|s| s.used < 0.2 && s.used > 0.0));
    assert_eq!(s.borrowed.iter().collect::<Vec<_>>(), ["donor"]);
    // The floor keeps what it has.
    assert_eq!(s.left_out.len(), 1);
    assert!(s.left_out[0].what.contains("floor"), "{:?}", s.left_out);

    let l = s.layout(&[true, true], None).unwrap();
    assert_eq!(l.scale, 1.0);
    assert_eq!(l.size, [128, 64]);
    let (change, colour) = s.build(&l).unwrap();
    let done = s
        .commit(change, &dir.path().join("backup"), vec![])
        .unwrap();
    assert!(colour.ends_with("mat/tex/car_u1_alb.dds"), "{colour:?}");

    let after = fs::read_to_string(&file).unwrap();
    assert!(!after.contains("donor::"));
    assert!(after.contains("msh/floor.msh\", materials = { \"mat/a.mtl\" }"));
    // DXT1 keeps colours to within a few shades.
    assert_eq!(differing(&before, &look(&ws, &file), 8), 0);
    let size = |n: &str| {
        let b = fs::read(colour.with_file_name(n)).unwrap();
        texture::dds_levels(&b).unwrap()
    };
    assert_eq!(size("car_u1_alb.dds"), (128, 64, 8));
    // Half of the colour sheet, as before.
    assert_eq!(size("car_u1_mga.dds"), (64, 32, 7));

    fileops::undo(&done, &dir.path().join("backup"), vec![]).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
    assert!(!colour.exists());
}

#[test]
fn a_smaller_sheet_and_a_single_source() {
    let dir = tempfile::tempdir().unwrap();
    let (ws, file) = spliced(dir.path());
    let before = look(&ws, &file);
    let s = Survey::of(&ws, &file).unwrap();
    assert!(s.layout(&[false, false], None).is_err());

    // Only the donor's: the body's own material stays.
    let donor = s.sources.iter().position(|s| s.materials == ["b"]).unwrap();
    let picked = [donor == 0, donor == 1];
    let (c, _) = s.build(&s.layout(&picked, None).unwrap()).unwrap();
    assert!(c.text.contains("mat/a.mtl") && !c.text.contains("donor::"));

    // Half the detail still shows the same colours in the middle of each tile.
    let l = s.layout(&[true, true], Some([64, 64])).unwrap();
    assert!(l.scale < 1.0 && l.scale > 0.4, "{}", l.scale);
    let (c, _) = s.build(&l).unwrap();
    s.commit(c, &dir.path().join("backup"), vec![]).unwrap();
    assert_eq!(differing(&before, &look(&ws, &file), 24), 0);
}

/// Set `SHRINK_MDL` to a model inside a mod to try it on a copy of that mod.
/// `SHRINK_KEEP` is where the copy goes.
#[test]
fn a_real_one() {
    let Some(mdl) = std::env::var_os("SHRINK_MDL").map(PathBuf::from) else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let to = std::env::var_os("SHRINK_KEEP").map_or(tmp.path().join("mod"), PathBuf::from);
    let root = tpf3_formats::scene::mod_root_of(&mdl).unwrap();
    fn copy(a: &Path, b: &Path) {
        fs::create_dir_all(b).unwrap();
        for e in fs::read_dir(a).unwrap().flatten() {
            let to = b.join(e.file_name());
            if e.path().is_dir() {
                copy(&e.path(), &to);
            } else {
                fs::copy(e.path(), to).unwrap();
            }
        }
    }
    copy(&root, &to);
    let file = to.join(mdl.strip_prefix(&root).unwrap());
    let ws = Workspace::new(&to);
    let before = look(&ws, &file);
    let t = std::time::Instant::now();
    let s = Survey::of(&ws, &file).unwrap();
    println!("survey {:?}", t.elapsed());
    for s in &s.sources {
        println!(
            "{:?} {:?} used {:.0}% decal {} {:?}",
            s.maps
                .values()
                .map(|p| p.file_name().unwrap())
                .collect::<Vec<_>>(),
            s.size,
            s.used * 100.0,
            s.decal,
            s.materials
        );
    }
    println!("left out: {:#?}", s.left_out);
    let picked: Vec<bool> = s.sources.iter().map(|s| !s.decal).collect();
    let t = std::time::Instant::now();
    let l = s.layout(&picked, None).unwrap();
    println!(
        "layout {:?}: {:?} filled {:.0}%",
        t.elapsed(),
        l.size,
        l.filled * 100.0
    );
    let t = std::time::Instant::now();
    let (c, colour) = s.build(&l).unwrap();
    println!("build {:?}: {}", t.elapsed(), c.what);
    s.preview(&l, 1024)
        .unwrap()
        .save(to.join("after.png"))
        .unwrap();
    for i in 0..s.sources.len() {
        (s.preview_source(i, 1024).unwrap())
            .save(to.join(format!("before{i}.png")))
            .unwrap();
    }
    s.commit(c, &to.join("backup"), vec![]).unwrap();
    let after = look(&ws, &file);
    println!("{colour:?}: {} spots", after.len());
    for by in [8, 16, 32, 64] {
        println!(
            "differ by more than {by}: {}",
            differing(&before, &after, by)
        );
    }
}
