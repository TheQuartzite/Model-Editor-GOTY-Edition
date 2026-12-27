//! What Validate says about uploading a mod, on small mods written to disk.

use std::fs;
use std::path::Path;

use tpf3_formats::publish::Audience;
use tpf3_formats::repair::Repair;
use tpf3_formats::validate::{validate, validate_for, About, IssueKind, Report, Severity};
use tpf3_formats::workspace::Workspace;

fn write(root: &Path, rel: &str, bytes: impl AsRef<[u8]>) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend(w.to_be_bytes());
    b.extend(h.to_be_bytes());
    b
}

fn dds(w: u32, h: u32) -> Vec<u8> {
    let levels = tpf3_formats::texture::levels_for(w, h);
    tpf3_formats::texture::dds_header(w, h, levels, tpf3_formats::texture::DdsKind::Bc1)
}

/// Two LODs with one small mesh each: a mod nobody can object to.
fn good(root: &Path) {
    write(
        root,
        "mod.json",
        r#"{ "modId": "quarter_bus", "revision": 1, "severityAdd": "None", "severityRemove": "Warning" }"#,
    );
    write(
        root,
        "_metadata/modinfo.json",
        r#"{ "name": "Bus", "description": "A bus.", "tags": ["Bus"], "authors": [] }"#,
    );
    write(root, "_metadata/0.png", png(1920, 1080));
    let lod = |n: usize| {
        format!(
            "{{ node = {{ name = \"body\", mesh = \"b{n}.msh\", materials = {{ \"b.mtl\" }} }}, visibleFrom = {}, visibleTo = {} }},",
            n * 100,
            n * 100 + 100
        )
    };
    write(
        root,
        "content/bus/bus.mdl",
        format!(
            "function data() return {{ version = 2, lods = {{ {}{} }} }} end",
            lod(0),
            lod(1)
        ),
    );
    for n in 0..2 {
        write(root, &format!("content/bus/b{n}.msh"), "function data() return { subMeshes = { { indices = { position = { count = 1200, offset = 0 } } } } } end");
        write(root, &format!("content/bus/b{n}.msh.blob"), [0]);
    }
    write(root, "content/bus/b.mtl", "function data() return { type = \"PHYSICAL\", params = { map_albedo = { fragmentSamplers = { albedoTex = { fileName = \"b.dds\" } } } } } end");
    write(root, "content/bus/b.dds", dds(64, 32));
}

fn report(root: &Path, a: Audience) -> Report {
    validate_for(&Workspace::new(root), a)
}

fn said(r: &Report, about: About) -> Vec<String> {
    (r.issues.iter())
        .filter(|i| i.about == about && i.severity == Severity::Info)
        .map(|i| format!("{}: {}", i.file.as_deref().unwrap_or("-"), i.message))
        .collect()
}

#[test]
fn a_mod_by_the_rules_gets_no_notes() {
    let d = tempfile::tempdir().unwrap();
    good(d.path());
    let r = report(d.path(), Audience::ModIoAndConsoles);
    assert_eq!(r.issues, []);
}

#[test]
fn what_mod_io_refuses_is_only_a_note() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    good(root);
    write(
        root,
        "mod.json",
        r#"{ "modId": "quarter_bus", "revision": 1 }"#,
    );
    write(
        root,
        "_metadata/modinfo.json",
        r#"{ "name": "Bus", "tags": ["Repaint"] }"#,
    );
    write(root, "_metadata/0.png", png(1280, 720));
    write(root, "install.sh", "echo");
    write(root, "content/bus/body.psd", "x");
    write(root, "Read Me.txt", "hello");
    write(root, "strings.json", b"\xef\xbb\xbf{}");
    write(root, "content/bus/b.dds", dds(96, 32));
    write(root, "content/bus/b1.msh.blob", vec![0; 300 * 1024]);
    write(root, "content/shaders/glow.frag", "void main() {}");

    let r = report(root, Audience::ModIoAndConsoles);
    let all = said(&r, About::ModIo).join("\n");
    for want in [
        "mod.json: severityRemove isn't set",
        "_metadata/modinfo.json: the mod has no description",
        "_metadata/modinfo.json: not a tag that Mod.io knows: Repaint",
        "_metadata/0.png: the picture is 1280 x 720",
        "install.sh: a program or script file",
        "content/bus/body.psd: a working file",
        "Read Me.txt: the file name has capitals or spaces",
        "strings.json: the file starts with a byte order mark",
        "content/bus/b.dds: the sides of this texture aren't powers of two",
        "content/bus/bus.mdl: the mesh b1.msh in the farthest LOD is 300 KB",
    ] {
        assert!(all.contains(want), "no \"{want}\" in:\n{all}");
    }
    assert_eq!(said(&r, About::ModIo).len(), 10, "{all}");
    assert_eq!(said(&r, About::Consoles).len(), 1);
    // Nothing of it counts as a problem of the mod.
    assert_eq!(
        (r.count(Severity::Error), r.count(Severity::Warning)),
        (0, 0)
    );
    let repairs: Vec<_> = r.issues.iter().filter_map(|i| i.repair).collect();
    assert_eq!(repairs, [Repair::Severity]);

    // Picked out by kind, as in the Problems list.
    assert_eq!(r.of_kind(None).len(), r.issues.len());
    assert!(r.of_kind(Some(IssueKind::Error)).is_empty());
    let modio = r.of_kind(Some(IssueKind::Note(About::ModIo)));
    assert_eq!(modio.len(), r.notes(About::ModIo));
    assert!(modio.iter().all(|&i| r.issues[i].about == About::ModIo));

    let pc = report(root, Audience::ModIo);
    assert_eq!(said(&pc, About::ModIo).len(), 10);
    assert_eq!(pc.notes(About::Consoles), 0);
    let mine = validate(&Workspace::new(root));
    assert_eq!(mine.notes(About::ModIo) + mine.notes(About::Consoles), 0);
}

#[test]
fn too_many_draw_calls_are_noted_for_any_mod() {
    let d = tempfile::tempdir().unwrap();
    good(d.path());
    // Five different materials on the same mesh in the last LOD.
    let nodes: String = (0..5)
        .map(|i| {
            format!("{{ name = \"p{i}\", mesh = \"b1.msh\", materials = {{ \"m{i}.mtl\" }} }},")
        })
        .collect();
    let mdl = fs::read_to_string(d.path().join("content/bus/bus.mdl")).unwrap();
    let far = "name = \"body\", mesh = \"b1.msh\", materials = { \"b.mtl\" }";
    assert!(mdl.contains(far));
    let new = format!("name = \"body\", children = {{ {nodes} }}");
    write(d.path(), "content/bus/bus.mdl", mdl.replace(far, &new));
    let r = validate(&Workspace::new(d.path()));
    assert_eq!(
        said(&r, About::Speed),
        ["content/bus/bus.mdl: LOD 1, the farthest, has 5 draw calls (aim for 1)"]
    );
}
