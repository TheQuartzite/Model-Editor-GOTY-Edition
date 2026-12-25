//! The 3D preview's model assembly, on a small mod written to a temp folder.

use std::fs;
use std::path::Path;

use tpf3_formats::mdl::Mdl;
use tpf3_formats::scene::{self, ModelLocation};
use tpf3_formats::workspace::Workspace;

/// A one-triangle mesh: positions (0,0,0) (1,0,0) (0,1,0), one normal, UVs.
fn write_triangle(dir: &Path, name: &str) {
    let mut blob = Vec::new();
    for f in [
        0f32, 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 1., 0., 0., 1.,
    ] {
        blob.extend(f.to_le_bytes());
    }
    for i in [0u32, 1, 2, 0, 0, 0] {
        blob.extend(i.to_le_bytes());
    }
    // positions 0..36, normal 36..48, uv 48..72, position idx 72..84, normal idx 84..96
    let src = "function data() return {
        subMeshes = { { indices = {
            position = { count = 12, offset = 72 }, normal = { count = 12, offset = 84 },
            uv0 = { count = 12, offset = 72 } } } },
        vertexAttr = {
            position = { count = 36, numComp = 3, offset = 0 },
            normal = { count = 12, numComp = 3, offset = 36 },
            uv0 = { count = 24, numComp = 2, offset = 48 } },
    } end";
    fs::write(dir.join(format!("{name}.msh")), src).unwrap();
    fs::write(dir.join(format!("{name}.msh.blob")), blob).unwrap();
}

fn bgra_dds(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[0..4].copy_from_slice(b"DDS ");
    b[12..16].copy_from_slice(&h.to_le_bytes());
    b[16..20].copy_from_slice(&w.to_le_bytes());
    b[80..84].copy_from_slice(&0x41u32.to_le_bytes());
    b[88..92].copy_from_slice(&32u32.to_le_bytes());
    b[92..96].copy_from_slice(&0x00ff_0000u32.to_le_bytes());
    b[104..108].copy_from_slice(&0xff00_0000u32.to_le_bytes());
    for _ in 0..w * h {
        b.extend_from_slice(&px);
    }
    b
}

#[test]
fn assembles_nodes_materials_and_textures() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my_bus");
    let v = root.join("content/vehicle/bus/my_bus");
    for d in ["msh", "mat", "tex"] {
        fs::create_dir_all(v.join(d)).unwrap();
    }
    fs::write(root.join("mod.json"), r#"{"modId":"my_bus","revision":1}"#).unwrap();
    write_triangle(&v.join("msh"), "body");
    // A texture path relative to the material, and one as a .dds that only exists as .tga.
    fs::write(
        v.join("mat/body.mtl"),
        r#"function data() return { type = "PHYSICAL_NRML_MAP",
            params = { map_albedo_opacity = { fragmentSamplers = { albedoOpacityTex = { fileName = "../tex/x.dds" } } } } } end"#,
    )
    .unwrap();
    fs::write(
        v.join("mat/glass.mtl"),
        r#"function data() return { type = "PHYS_TRANSPARENT_NRML_MAP",
            params = { map_albedo_opacity = { fragmentSamplers = { albedoOpacityTex = { fileName = "/vehicle/bus/my_bus/tex/glass.dds" } } } } } end"#,
    )
    .unwrap();
    fs::write(v.join("tex/glass.dds"), bgra_dds(2, 2, [255, 0, 0, 128])).unwrap();
    let mdl_src = r#"function data() return {
        version = 2,
        lods = {
            { node = { name = "root", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 5,0,0,1 }, children = {
                { name = "body", mesh = "msh/body.msh", materials = { "mat/glass.mtl" } },
                { name = "wheel", mesh = "msh/body.msh", materials = { "mat/glass.mtl" },
                  transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,2,1 } },
                { name = "gone", mesh = "msh/missing.msh", materials = { "mat/body.mtl" } },
            } }, visibleFrom = 0, visibleTo = 100 },
            { node = { name = "lod1", mesh = "msh/body.msh", materials = { "mat/body.mtl" } } },
        },
    } end"#;
    let mdl_file = v.join("my_bus.mdl");
    fs::write(&mdl_file, mdl_src).unwrap();

    let ws = Workspace::new(scene::mod_root_of(&mdl_file).unwrap());
    let loc = ModelLocation::find(&ws, &mdl_file);
    assert_eq!(
        loc.at.as_ref().unwrap().content_path,
        "vehicle/bus/my_bus/my_bus.mdl"
    );
    let mdl = Mdl::parse(mdl_src).unwrap();

    let sc = scene::build(&ws, &loc, &mdl, 0);
    assert_eq!(sc.lod_count, 2);
    assert_eq!(sc.parts.len(), 2);
    assert_eq!(sc.parts[0].positions[1], [6.0, 0.0, 0.0]);
    assert_eq!(sc.parts[1].positions[0], [5.0, 0.0, 2.0]);
    assert_eq!(sc.parts[0].uvs[1], [1.0, 0.0]);
    // Both nodes share one material and one decoded texture.
    assert_eq!(sc.materials.len(), 1);
    let glass = &sc.materials[0];
    assert!(glass.transparent);
    let tex = &sc.textures[glass.albedo.as_ref().unwrap()];
    assert_eq!(&tex.pixels[0..4], &[0, 0, 255, 128]);
    assert_eq!(sc.triangles, 2);
    assert_eq!(sc.problems.len(), 1, "{:?}", sc.problems);
    assert!(
        sc.problems[0].contains("\"root/gone\""),
        "{:?}",
        sc.problems
    );

    // LOD 1: the material's texture is missing, which is listed but not fatal.
    let sc = scene::build(&ws, &loc, &mdl, 1);
    assert_eq!(sc.parts.len(), 1);
    assert!(sc.materials[0].albedo.is_none());
    assert!(
        sc.problems.iter().any(|p| p.contains("../tex/x.dds")),
        "{:?}",
        sc.problems
    );
}

/// A TPF2 mod run through the Convert tool: TPF2-style materials (`fileName`
/// straight under the map, path from `textures/`), a mixed-case file name.
#[test]
fn shows_textures_of_converted_tpf2_mods() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("class_701");
    let c = root.join("content");
    let model = c.join("models/model/vehicle/train/class701");
    let mat = c.join("models/material/vehicle/train/class701");
    let mesh = c.join("models/mesh/vehicle/train/class701");
    let tex = c.join("textures/vehicle/train/class701");
    for d in [&model, &mat, &mesh, &tex] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(
        root.join("mod.json"),
        r#"{"modId":"class_701","revision":1}"#,
    )
    .unwrap();
    write_triangle(&mesh, "body");
    fs::write(
        mat.join("body.mtl"),
        r#"function data() return { type = "PHYSICAL_NRML_MAP_CBLEND_DIRT",
            params = {
                map_albedo_opacity = { fileName = "vehicle/train/class701/body_albedo.dds", type = "TWOD" },
                map_metal_gloss_ao = { fileName = "vehicle/train/class701/Body_MGA.dds" },
            } } end"#,
    )
    .unwrap();
    fs::write(
        tex.join("body_albedo.dds"),
        bgra_dds(1, 1, [0, 255, 0, 255]),
    )
    .unwrap();
    fs::write(tex.join("body_mga.dds"), bgra_dds(1, 1, [0, 0, 0, 255])).unwrap();
    let mdl_src = r#"function data() return { version = 2, lods = {
        { node = { name = "body", mesh = "/models/mesh/vehicle/train/class701/body.msh",
                   materials = { "/models/material/vehicle/train/class701/body.mtl" } },
          visibleFrom = 0, visibleTo = 100 } } } end"#;
    let mdl_file = model.join("c701.mdl");
    fs::write(&mdl_file, mdl_src).unwrap();

    let ws = Workspace::new(scene::mod_root_of(&mdl_file).unwrap());
    let loc = ModelLocation::find(&ws, &mdl_file);
    let sc = scene::build(&ws, &loc, &Mdl::parse(mdl_src).unwrap(), 0);
    assert!(sc.problems.is_empty(), "{:?}", sc.problems);
    let m = &sc.materials[0];
    assert_eq!(
        &sc.textures[m.albedo.as_ref().unwrap()].pixels,
        &[0, 255, 0, 255]
    );
    assert!(m.mga.is_some(), "Body_MGA.dds found as body_mga.dds");
}

/// A multiple unit: cars resolved relative to the .mu.lua, placed one behind
/// the other, the turned one facing backwards.
#[test]
fn lines_up_the_cars_of_a_multiple_unit() {
    use tpf3_formats::mu::{self, MultipleUnit};
    use tpf3_formats::scene::ConsistCar;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my_train");
    let v = root.join("content/vehicle/train/my_train");
    fs::create_dir_all(v.join("msh")).unwrap();
    fs::write(
        root.join("mod.json"),
        r#"{"modId":"my_train","revision":1}"#,
    )
    .unwrap();
    write_triangle(&v.join("msh"), "tri");
    // The triangle spans x 0..1; scaled by 10 along x it's a 10 m "car".
    let car = r#"function data() return { version = 2, lods = { { node = { name = "body",
        mesh = "msh/tri.msh", materials = { },
        transf = { 10,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1 } } } },
        metadata = { transportVehicle = { reversible = true } } } end"#;
    fs::write(v.join("head.mdl"), car).unwrap();
    fs::write(v.join("coach.mdl"), car).unwrap();
    let mu_file = v.join("my_train.mu.lua");
    let mu_src = r#"function data() return { vehicles = {
        { name = "head.mdl", forward = true }, { name = "coach.mdl", forward = true },
        { name = "head.mdl", forward = false } }, name = _("Test") } end"#;
    fs::write(&mu_file, mu_src).unwrap();

    let ws = Workspace::new(scene::mod_root_of(&mu_file).unwrap());
    let (unit, w) = MultipleUnit::parse(mu_src).unwrap();
    assert!(w.is_empty());
    let cars: Vec<ConsistCar> = unit
        .parts
        .iter()
        .map(|p| {
            let f = mu::locate_part(&ws, &mu_file, &p.name).unwrap();
            ConsistCar {
                label: p.name.clone(),
                model: ModelLocation::find(&ws, &f),
                mdl: Mdl::parse(fs::read_to_string(&f).unwrap()).unwrap(),
                forward: p.forward,
            }
        })
        .collect();
    assert_eq!(
        mu::part_name_for(&ws, &mu_file, &v.join("coach.mdl")),
        "coach.mdl"
    );
    let sc = scene::build_consist(&ws, &cars, 0, Default::default());
    assert_eq!(sc.parts.len(), 3);
    assert!(
        sc.problems.iter().all(|p| !p.contains("not found")),
        "{:?}",
        sc.problems
    );
    let xs = |i: usize| -> Vec<f32> { sc.parts[i].positions.iter().map(|p| p[0]).collect() };
    // 30 m of train centred on 0: the front car fills 5..15.
    assert_eq!(xs(0), vec![5.0, 15.0, 5.0]);
    // Second car right behind it.
    assert_eq!(xs(1), vec![-5.0, 5.0, -5.0]);
    // Third car turned round: mirrored in x and y, still filling -15..-5.
    assert_eq!(xs(2), vec![-5.0, -15.0, -5.0]);
    assert_eq!(sc.parts[2].positions[2][1], -1.0);
    assert_eq!(sc.bb_min[0], -15.0);
    assert_eq!(sc.bb_max[0], 15.0);
    // Nodes and their rest places came along, per car.
    assert_eq!(sc.nodes.len(), 3);
    assert_eq!(sc.parts[2].node, 2);
}

/// The preview's reflections need the normal map (kept compressed for the GPU) and
/// the material's scales, in TPF3's layout and in TPF2's flat one.
#[test]
fn reads_what_changes_how_a_material_looks() {
    use tpf3_formats::scene::MaterialLook;
    use tpf3_formats::texture::{encode_dds, DdsKind, GpuFormats};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my_bus");
    let v = root.join("content/vehicle/bus/my_bus");
    for d in ["msh", "mat/tex"] {
        fs::create_dir_all(v.join(d)).unwrap();
    }
    fs::write(root.join("mod.json"), r#"{"modId":"my_bus","revision":1}"#).unwrap();
    write_triangle(&v.join("msh"), "body");
    fs::write(
        v.join("mat/body.mtl"),
        r#"function data() return { type = "PHYSICAL_NRML_MAP", params = {
            map_albedo_gloss = { fragmentSamplers = { t = { fileName = "tex/a.dds" } } },
            map_normal = { fragmentSamplers = { normalTex = { fileName = "tex/n.dds", redGreen = true } } },
            albedo_scale = { fragmentProperties = { { albedoScale = { 51/255, 1, 2.5 } } } },
            alpha_scale = { fragmentProperties = { { alphaScale = 1.5 } } },
            normal_scale = { fragmentProperties = { { normalScale = 0.4 } } },
        } } end"#,
    )
    .unwrap();
    fs::write(v.join("mat/tex/a.dds"), bgra_dds(1, 1, [9, 9, 9, 128])).unwrap();
    let grey = |s| image::RgbaImage::from_pixel(s, s, image::Rgba([128; 4]));
    let levels = [grey(8), grey(4), grey(2), grey(1)];
    fs::write(v.join("mat/tex/n.dds"), encode_dds(&levels, DdsKind::Bc5)).unwrap();
    let mdl_src = r#"function data() return { version = 2, lods = { { node = {
        name = "body", mesh = "msh/body.msh", materials = { "mat/body.mtl" } },
        visibleFrom = 0, visibleTo = 100 } } } end"#;
    let file = v.join("my_bus.mdl");
    fs::write(&file, mdl_src).unwrap();
    let ws = Workspace::new(&root);
    let loc = ModelLocation::find(&ws, &file);
    let gpu = GpuFormats {
        rgtc: true,
        ..Default::default()
    };
    let sc = scene::build_for_gpu(&ws, &loc, &Mdl::parse(mdl_src).unwrap(), 0, gpu);
    assert!(sc.problems.is_empty(), "{:?}", sc.problems);
    let m = &sc.materials[0];
    assert!(m.gloss_in_alpha);
    assert_eq!(m.look.albedo_scale, [0.2, 1.0, 2.5]);
    assert_eq!(m.look.alpha_scale, 1.5);
    assert_eq!(m.look.normal_scale, 0.4);
    assert_eq!(m.look.emissive_color, [1.0; 3]);
    let n = &sc.gpu_textures[m.normal.as_ref().unwrap()];
    assert_eq!((n.width, n.levels.len()), (8, 4));

    let flat = tpf3_formats::mtl::Mtl::parse(
        "function data() return { params = { albedo_scale = { albedoScale = { 1, 0.5, 0.5 } } } } end",
    )
    .unwrap();
    assert_eq!(MaterialLook::read(&flat).albedo_scale, [1.0, 0.5, 0.5]);
}
