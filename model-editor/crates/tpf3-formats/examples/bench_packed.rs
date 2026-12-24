//! Rough timing of a model that borrows many parts from a packed game archive, one
//! of whose files is damaged, in a mod with many models. Not a test: run it by hand
//! to compare changes.
//!
//! `cargo run --release -p tpf3-formats --example bench_packed [folder]`
//!
//! With a folder, the test files are left there.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

use tpf3_formats::mdl::Mdl;
use tpf3_formats::scene::{self, ModelLocation};
use tpf3_formats::workspace::Workspace;

const PARTS: usize = 45;
const TEXTURES: usize = 30;
const TEXTURE_BYTES: usize = 4 << 20;
const MODELS: usize = 30;
const OTHER_MODS: usize = 400;

const MESH: &str = "function data() return { subMeshes = { { indices = {
    position = { count = 12, offset = 36 } } } },
    vertexAttr = { position = { count = 36, numComp = 3, offset = 0 } } } end";

fn mesh_blob() -> Vec<u8> {
    let at = [0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let mut b: Vec<u8> = at.iter().flat_map(|f| f.to_le_bytes()).collect();
    b.extend([0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()));
    b
}

fn make_game(game: &Path) {
    let dir = game.join("base/content/vehicle/train");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("el_18.zip");
    let mut w = zip::ZipWriter::new(fs::File::create(&file).unwrap());
    let plain =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut put = |name: String, data: &[u8]| {
        w.start_file(name, plain).unwrap();
        w.write_all(data).unwrap();
    };
    for i in 0..PARTS {
        put(format!("el_18/msh/p{i}.msh"), MESH.as_bytes());
        put(format!("el_18/msh/p{i}.msh.blob"), &mesh_blob());
    }
    put(
        "el_18/mat/el_18_body.mtl".into(),
        br#"function data() return { type = "PHYSICAL", params = {} } end"#,
    );
    for i in 0..TEXTURES {
        put(format!("el_18/tex/t{i}.dds"), &vec![i as u8; TEXTURE_BYTES]);
    }
    put("el_18/tex/broken.dds".into(), b"THIS ENTRY IS DAMAGED");
    w.finish().unwrap();
    let mut bytes = fs::read(&file).unwrap();
    let at = bytes
        .windows(21)
        .rposition(|w| w == b"THIS ENTRY IS DAMAGED")
        .unwrap();
    bytes[at] = b'X';
    fs::write(&file, bytes).unwrap();
}

fn main() {
    let temp = tempfile::tempdir().unwrap();
    let d = std::env::args()
        .nth(1)
        .map_or_else(|| temp.path().to_path_buf(), Into::into);
    std::env::set_var("TPF3ME_UNPACK_DIR", d.join("cache"));
    make_game(&d.join("game"));
    for i in 0..OTHER_MODS {
        let m = d.join(format!("mods/m{i}"));
        fs::create_dir_all(m.join("content")).unwrap();
        fs::write(m.join("mod.json"), format!(r#"{{"modId":"m{i}"}}"#)).unwrap();
    }
    let my = d.join("my_mod");
    let dir = my.join("content/vehicle/train");
    fs::create_dir_all(&dir).unwrap();
    fs::write(my.join("mod.json"), r#"{"modId":"my","revision":1}"#).unwrap();
    let nodes: String = (0..PARTS)
        .map(|i| {
            format!(
                r#"{{ name = "p{i}", mesh = "::/vehicle/train/el_18/msh/p{i}.msh",
                materials = {{ "::/vehicle/train/el_18/mat/el_18_body.mtl" }} }},"#
            )
        })
        .collect();
    let src = format!(
        r#"function data() return {{ version = 2, lods = {{ {{ node = {{ name = "RootNode",
        children = {{ {nodes} }} }}, visibleFrom = 0, visibleTo = 1000 }} }} }} end"#
    );
    for i in 0..MODELS {
        fs::write(dir.join(format!("a{i}.mdl")), &src).unwrap();
    }

    let mut ws = Workspace::new(&my);
    assert!(ws.set_game_dir(&d.join("game")));
    ws.add_mods_dir(&d.join("mods"));
    let file = dir.join("a0.mdl");
    let model = ModelLocation {
        at: ws.resolve_file(&file),
        file,
    };
    let mdl = Mdl::parse(src).unwrap();
    for what in ["first", "second"] {
        let t = Instant::now();
        let sc = scene::build(&ws, &model, &mdl, 0);
        println!("open the model, {what} time: {:?}", t.elapsed());
        assert_eq!(sc.parts.len(), PARTS, "{:?}", sc.problems);
        let stale = sc
            .watched
            .iter()
            .filter(|(p, t)| scene::mtime(p) != *t)
            .count();
        println!("  files that look changed right after: {stale}");
    }
    let t = Instant::now();
    let r = tpf3_formats::validate::validate(&ws);
    println!(
        "validate {} models: {:?} ({} issues)",
        r.models_checked,
        t.elapsed(),
        r.issues.len()
    );
}
