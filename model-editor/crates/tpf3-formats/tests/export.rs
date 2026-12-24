//! Exporting a copied mod without the files it shares with the original.

use std::fs;
use std::path::Path;

use tpf3_formats::deps;
use tpf3_formats::export::{self, Action};
use tpf3_formats::modjson::ModJson;
use tpf3_formats::workspace::Workspace;

fn write(p: &Path, b: impl AsRef<[u8]>) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, b).unwrap();
}

fn lua(body: &str) -> String {
    format!("function data()\nreturn {body}\nend\n")
}

/// The original mod (as the Mod Hub has it) and a copy of it in `mods/`.
fn setup(t: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let orig = t.join("hub/777");
    let c = orig.join("content/vehicle/bus");
    write(
        &orig.join("mod.json"),
        r#"{ "modId": "base_bus", "revision": 1 }"#,
    );
    write(
        &orig.join("_metadata/modinfo.json"),
        r#"{ "name": "Base Bus" }"#,
    );
    write(
        &c.join("bus.mdl"),
        lua(
            r#"{ lods = { { meshes = { { mesh = "mesh/body.msh", materials = { "mat/body.mtl", "mat/glass.mtl", "wheels_lib::/mat/wheel.mtl" } } } } } }"#,
        ),
    );
    write(&c.join("mesh/body.msh"), lua("{ vertexAttr = { } }"));
    write(&c.join("mesh/body.msh.blob"), [1u8, 2, 3, 4, 5, 6, 7, 8]);
    let tex = |n: &str| {
        lua(&format!(
            r#"{{ type = "PHYS", params = {{ map_albedo_opacity = {{ fragmentSamplers = {{ s = {{ fileName = "/vehicle/bus/tex/{n}" }} }} }} }} }}"#
        ))
    };
    write(
        &c.join("mat/body.mtl"),
        lua(
            r#"{ type = "PHYS", params = { map_albedo_opacity = { fragmentSamplers = { s = { fileName = "/vehicle/bus/tex/body_alb.dds" } } }, map_normal = { fragmentSamplers = { s = { fileName = "/vehicle/bus/tex/body_nrm.dds" } } } } }"#,
        ),
    );
    write(&c.join("mat/glass.mtl"), tex("glass_alb.dds"));
    write(&c.join("tex/body_alb.dds"), b"DDS original paint");
    write(&c.join("tex/body_nrm.dds"), b"DDS normals");
    write(&c.join("tex/glass_alb.dds"), b"DDS glass");

    // The copy: same files, new id, a repainted body, a renamed copy of the
    // normal map, a script that names the glass texture, and some junk.
    let copy = t.join("mods/my_bus");
    copy_tree(&orig, &copy);
    write(
        &copy.join("mod.json"),
        r#"{ "modId": "my_bus", "revision": 1 }"#,
    );
    write(
        &copy.join("_metadata/modinfo.json"),
        r#"{ "name": "My Bus" }"#,
    );
    let cc = copy.join("content/vehicle/bus");
    write(
        &cc.join("bus.mdl"),
        fs::read_to_string(c.join("bus.mdl"))
            .unwrap()
            .replace("{ lods", "{ -- mine\n lods"),
    );
    write(&cc.join("tex/body_alb.dds"), b"DDS MY paint");
    write(&cc.join("tex/body_alb.dds~"), b"editor junk");
    write(
        &copy.join("content/scripts/glass.tl"),
        "local t = \"glass_alb.dds\" .. suffix",
    );
    (orig, copy)
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        let d = to.join(e.file_name());
        if e.path().is_dir() {
            copy_tree(&e.path(), &d);
        } else {
            fs::copy(e.path(), d).unwrap();
        }
    }
}

#[test]
fn leaves_out_shared_files_and_points_at_the_original() {
    let t = tempfile::tempdir().unwrap();
    let (orig, copy) = setup(t.path());
    let mut ws = Workspace::new(&copy);
    ws.add_hub_dir(&t.path().join("hub"));
    let ds = deps::find(&ws, &deps::hub_index(&[t.path().join("hub")]));
    let sources = export::default_sources(&ws, &ds, Some(&orig));
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].modio_id.as_deref(), Some("777"));

    let staging = t.path().join("staging");
    let plan = export::plan(&ws, &sources, &staging).unwrap();
    let act = |rel: &str| {
        plan.files
            .iter()
            .find(|f| f.rel == rel)
            .unwrap_or_else(|| panic!("{rel} not listed"))
            .action
            .clone()
    };
    let b = "content/vehicle/bus/";
    assert_eq!(act(&format!("{b}bus.mdl")), Action::Rewritten(1));
    assert_eq!(
        act(&format!("{b}mesh/body.msh")),
        Action::LeftOut("base_bus::/vehicle/bus/mesh/body.msh".into())
    );
    assert!(matches!(
        act(&format!("{b}mesh/body.msh.blob")),
        Action::LeftOut(_)
    ));
    assert_eq!(
        act(&format!("{b}tex/body_alb.dds")),
        Action::Keep,
        "repainted texture stays"
    );
    assert_eq!(
        act(&format!("{b}mat/body.mtl")),
        Action::Rewritten(1),
        "its other texture points back"
    );
    assert!(matches!(
        act(&format!("{b}tex/body_nrm.dds")),
        Action::LeftOut(_)
    ));
    assert_eq!(
        act(&format!("{b}tex/glass_alb.dds")),
        Action::Keep,
        "a script names it"
    );
    assert_eq!(act(&format!("{b}mat/glass.mtl")), Action::Keep);
    assert_eq!(act(&format!("{b}tex/body_alb.dds~")), Action::Junk);
    // base_bus because files now come from it; wheels_lib because the model
    // already used it without mod.json saying so.
    assert_eq!(plan.added_deps, vec!["base_bus", "wheels_lib"]);

    let dest = export::write(&plan, false, &t.path().join("bak")).unwrap();
    assert_eq!(dest, staging.join("my_bus"));
    let mdl = fs::read_to_string(dest.join(format!("{b}bus.mdl"))).unwrap();
    assert!(
        mdl.contains(r#""base_bus::/vehicle/bus/mesh/body.msh""#),
        "{mdl}"
    );
    assert!(mdl.contains(r#""mat/body.mtl""#));
    let mtl = fs::read_to_string(dest.join(format!("{b}mat/body.mtl"))).unwrap();
    assert!(mtl.contains(r#""base_bus::/vehicle/bus/tex/body_nrm.dds""#));
    assert!(mtl.contains(r#""/vehicle/bus/tex/body_alb.dds""#));
    assert!(!dest.join(format!("{b}mesh/body.msh.blob")).exists());
    assert!(!dest.join(format!("{b}tex/body_alb.dds~")).exists());
    let mj: ModJson =
        serde_json::from_str(&fs::read_to_string(dest.join("mod.json")).unwrap()).unwrap();
    assert!(mj.depends_on("base_bus"));
    let info = fs::read_to_string(dest.join("_metadata/modinfo.json")).unwrap();
    assert!(info.contains("\"777\""), "{info}");
    // The working copy is untouched.
    assert!(copy.join(format!("{b}mesh/body.msh.blob")).exists());
    assert!(!fs::read_to_string(copy.join("mod.json"))
        .unwrap()
        .contains("base_bus"));

    // Exporting again needs "replace", which moves the old export aside.
    assert!(export::write(&plan, false, &t.path().join("bak")).is_err());
    export::write(&plan, true, &t.path().join("bak")).unwrap();
    assert_eq!(fs::read_dir(t.path().join("bak")).unwrap().count(), 1);
}

#[test]
fn a_texture_matches_anywhere_but_a_material_only_in_place() {
    let t = tempfile::tempdir().unwrap();
    let (orig, copy) = setup(t.path());
    // Move the copy's normal map elsewhere and point the material at it.
    let cc = copy.join("content/vehicle/bus");
    fs::create_dir_all(copy.join("content/textures")).unwrap();
    fs::rename(
        cc.join("tex/body_nrm.dds"),
        copy.join("content/textures/n.dds"),
    )
    .unwrap();
    let m = fs::read_to_string(cc.join("mat/body.mtl"))
        .unwrap()
        .replace("/vehicle/bus/tex/body_nrm.dds", "/textures/n.dds");
    fs::write(cc.join("mat/body.mtl"), m).unwrap();
    let mut ws = Workspace::new(&copy);
    ws.add_hub_dir(&t.path().join("hub"));
    let sources = export::default_sources(&ws, &[], Some(&orig));
    let plan = export::plan(&ws, &sources, &t.path().join("out")).unwrap();
    let f = plan
        .files
        .iter()
        .find(|f| f.rel == "content/textures/n.dds")
        .unwrap();
    assert_eq!(
        f.action,
        Action::LeftOut("base_bus::/vehicle/bus/tex/body_nrm.dds".into())
    );
}

#[test]
fn refuses_to_export_over_itself_and_keeps_everything_without_sources() {
    let t = tempfile::tempdir().unwrap();
    let (_, copy) = setup(t.path());
    let ws = Workspace::new(&copy);
    assert!(export::plan(&ws, &[], &t.path().join("mods")).is_err());
    let plan = export::plan(&ws, &[], &t.path().join("out")).unwrap();
    assert!(plan
        .files
        .iter()
        .all(|f| matches!(f.action, Action::Keep | Action::Junk)));
    assert_eq!(plan.added_deps, vec!["wheels_lib"]);
}
