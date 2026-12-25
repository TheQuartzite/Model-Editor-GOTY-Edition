//! Rough timing of what opening a model costs, on a made-up heavy vehicle mod and a
//! Mod Hub folder full of mods. Not a test: run it by hand to compare changes.
//!
//! `cargo run --release -p tpf3-formats --example bench_load [folder]`
//!
//! The folder (default: a temp folder) is filled once and reused.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use tpf3_formats::mdl::Mdl;
use tpf3_formats::scene::{self, ModelLocation};
use tpf3_formats::workspace::Workspace;

const NODES: usize = 240;
const MESHES: usize = 60;
const MATERIALS: usize = 24;
const TEX_SIZE: u32 = 2048;
const HUB_MODS: usize = 400;

/// A grid mesh of about `tris` triangles, one sub-mesh.
fn write_mesh(dir: &Path, name: &str, tris: usize) {
    let side = ((tris / 2) as f64).sqrt().ceil() as u32;
    let mut pos = Vec::new();
    let mut uv = Vec::new();
    for y in 0..=side {
        for x in 0..=side {
            pos.extend([
                x as f32 * 0.01,
                y as f32 * 0.01,
                ((x * y) % 7) as f32 * 0.001,
            ]);
            uv.extend([x as f32 / side as f32, y as f32 / side as f32]);
        }
    }
    let mut idx = Vec::new();
    let at = |x: u32, y: u32| y * (side + 1) + x;
    for y in 0..side {
        for x in 0..side {
            idx.extend([at(x, y), at(x + 1, y), at(x, y + 1)]);
            idx.extend([at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)]);
        }
    }
    let nrm = [0f32, 0.0, 1.0];
    let nidx = vec![0u32; idx.len()];
    let mut blob = Vec::new();
    let put_f = |v: &[f32], blob: &mut Vec<u8>| {
        let o = blob.len();
        for f in v {
            blob.extend(f.to_le_bytes());
        }
        (o, blob.len() - o)
    };
    let (po, pc) = put_f(&pos, &mut blob);
    let (no, nc) = put_f(&nrm, &mut blob);
    let (uo, uc) = put_f(&uv, &mut blob);
    let put_u = |v: &[u32], blob: &mut Vec<u8>| {
        let o = blob.len();
        for f in v {
            blob.extend(f.to_le_bytes());
        }
        (o, blob.len() - o)
    };
    let (pio, pic) = put_u(&idx, &mut blob);
    let (nio, nic) = put_u(&nidx, &mut blob);
    let src = format!(
        "function data() return {{
        subMeshes = {{ {{ indices = {{
            position = {{ count = {pic}, offset = {pio} }}, normal = {{ count = {nic}, offset = {nio} }},
            uv0 = {{ count = {pic}, offset = {pio} }} }} }} }},
        vertexAttr = {{
            position = {{ count = {pc}, numComp = 3, offset = {po} }},
            normal = {{ count = {nc}, numComp = 3, offset = {no} }},
            uv0 = {{ count = {uc}, numComp = 2, offset = {uo} }} }},
    }} end"
    );
    fs::write(dir.join(format!("{name}.msh")), src).unwrap();
    fs::write(dir.join(format!("{name}.msh.blob")), blob).unwrap();
}

/// A DX10 DDS of `w`×`w` with pseudo-random blocks of the given DXGI format.
fn write_dds(path: &Path, w: u32, dxgi: u32, block_bytes: usize, seed: u32) {
    let mut b = vec![0u8; 148];
    b[0..4].copy_from_slice(b"DDS ");
    b[12..16].copy_from_slice(&w.to_le_bytes());
    b[16..20].copy_from_slice(&w.to_le_bytes());
    b[80..84].copy_from_slice(&4u32.to_le_bytes());
    b[84..88].copy_from_slice(b"DX10");
    b[128..132].copy_from_slice(&dxgi.to_le_bytes());
    // A full mip chain, as game textures have.
    let levels = 32 - w.leading_zeros();
    b[8..12].copy_from_slice(&0x20000u32.to_le_bytes());
    b[28..32].copy_from_slice(&levels.to_le_bytes());
    let n: usize = (0..levels)
        .map(|i| ((w >> i).max(1) as usize).div_ceil(4).pow(2) * block_bytes)
        .sum();
    let mut x = seed.wrapping_mul(2654435761) | 1;
    b.reserve(n);
    for _ in 0..n {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        b.push(x as u8);
    }
    fs::write(path, b).unwrap();
}

fn make_vehicle(root: &Path) -> PathBuf {
    let v = root.join("content/vehicle/train/heavy");
    for d in ["msh", "mat", "tex"] {
        fs::create_dir_all(v.join(d)).unwrap();
    }
    fs::write(
        root.join("mod.json"),
        r#"{"modId":"heavy_train","revision":1}"#,
    )
    .unwrap();
    for i in 0..MESHES {
        write_mesh(&v.join("msh"), &format!("part{i}"), 1500);
    }
    for i in 0..MATERIALS {
        // Every third material shares a texture with the one before it.
        let t = i - (i % 3 == 2) as usize;
        fs::write(
            v.join(format!("mat/m{i}.mtl")),
            format!(
                r#"function data() return {{ type = "PHYSICAL_NRML_MAP",
            params = {{
              map_albedo_opacity = {{ fragmentSamplers = {{ albedoOpacityTex = {{ fileName = "/vehicle/train/heavy/tex/a{t}.dds" }} }} }},
              map_metal_gloss_ao = {{ fragmentSamplers = {{ metalGlossAoTex = {{ fileName = "/vehicle/train/heavy/tex/m{t}.dds" }} }} }},
            }} }} end"#
            ),
        )
        .unwrap();
        if t == i {
            // BC7 colour (the slow one to decode) and BC1 metal/gloss/AO.
            write_dds(
                &v.join(format!("tex/a{i}.dds")),
                TEX_SIZE,
                98,
                16,
                i as u32 + 1,
            );
            write_dds(
                &v.join(format!("tex/m{i}.dds")),
                TEX_SIZE,
                71,
                8,
                i as u32 + 99,
            );
        }
    }
    let mut nodes = String::new();
    for i in 0..NODES {
        nodes.push_str(&format!(
            "{{ name = \"n{i}\", mesh = \"msh/part{}.msh\", materials = {{ \"mat/m{}.mtl\" }}, transf = {{ 1,0,0,0, 0,1,0,0, 0,0,1,0, {},0,0,1 }} }},\n",
            i % MESHES,
            i % MATERIALS,
            i as f32 * 0.1
        ));
    }
    let mdl = format!(
        "function data() return {{ version = 2, lods = {{
            {{ node = {{ name = \"root\", children = {{ {nodes} }} }}, visibleFrom = 0, visibleTo = 1000 }},
        }} }} end"
    );
    let f = v.join("heavy.mdl");
    fs::write(&f, mdl).unwrap();
    f
}

fn make_hub(dir: &Path) {
    for i in 0..HUB_MODS {
        let m = dir.join(format!("{}", 3_000_000 + i)).join("mod");
        fs::create_dir_all(m.join("content")).unwrap();
        fs::write(
            m.join("mod.json"),
            format!(r#"{{"modId":"hub_mod_{i}","revision":1,"dependencies":null}}"#),
        )
        .unwrap();
        fs::write(
            m.join("modinfo.json"),
            format!(r#"{{"name":"Hub mod {i}"}}"#),
        )
        .unwrap();
    }
}

fn main() {
    let base = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("tpf3me-bench"));
    let root = base.join("heavy_train_1");
    let hub = base.join("hub");
    let mdl_file = root.join("content/vehicle/train/heavy/heavy.mdl");
    if !mdl_file.is_file() {
        let t = Instant::now();
        make_vehicle(&root);
        make_hub(&hub);
        eprintln!("made test files in {:.1}s", t.elapsed().as_secs_f64());
    }

    for run in 0..3 {
        let t = Instant::now();
        let mut ws = Workspace::new(&root);
        ws.add_hub_dir(&hub);
        let t_ws = t.elapsed();

        let t = Instant::now();
        let loc = ModelLocation::find(&ws, &mdl_file);
        let mdl = Mdl::parse(fs::read_to_string(&mdl_file).unwrap()).unwrap();
        let sc = scene::build(&ws, &loc, &mdl, 0);
        let t_scene = t.elapsed();

        let t = Instant::now();
        let report = tpf3_formats::validate::validate(&ws);
        let t_val = t.elapsed();

        let t = Instant::now();
        let gpu = tpf3_formats::texture::GpuFormats {
            rgtc: true,
            s3tc: true,
            bptc: true,
        };
        let sc_gpu = scene::build_for_gpu(&ws, &loc, &mdl, 0, gpu);
        let t_gpu = t.elapsed();
        println!(
            "run {run}: workspace ({} mods) {:>6.1} ms | scene ({} parts, {} tris, {} textures) {:>7.1} ms | validate ({} issues) {:>6.1} ms | scene, compressed textures kept ({}) {:>6.1} ms",
            ws.other_mods.len(),
            t_ws.as_secs_f64() * 1e3,
            sc.parts.len(),
            sc.triangles,
            sc.textures.len(),
            t_scene.as_secs_f64() * 1e3,
            report.issues.len(),
            t_val.as_secs_f64() * 1e3,
            sc_gpu.gpu_textures.len(),
            t_gpu.as_secs_f64() * 1e3,
        );
        assert!(sc.problems.is_empty(), "{:?}", sc.problems);
    }
}
