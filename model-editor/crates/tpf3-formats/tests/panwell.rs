//! Cutting a pan well into a small made-up train: a curved roof with a ceiling
//! under it, a pantograph on top, and a second LOD.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use tpf3_formats::fileops;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::msh::{self, RawAttr, RawMesh, RawSubMesh};
use tpf3_formats::mtl::Mtl;
use tpf3_formats::panwell::{self, CutModel, Finish, NodeMesh, Request, Well};
use tpf3_formats::scene::{self, ModelLocation};
use tpf3_formats::texture::{self, encode_tga, Rgba};
use tpf3_formats::workspace::Workspace;

type V3 = [f32; 3];

/// Height of the curved roof at `y`.
fn roof_z(y: f64) -> f64 {
    4.0 - 0.1 * y * y
}

fn mesh(parts: usize) -> RawMesh {
    RawMesh {
        attrs: vec![
            RawAttr::new("position", 3),
            RawAttr::new("uv0", 2),
            RawAttr::new("normal", 3),
            RawAttr::new("tangent", 4),
            RawAttr::new("uv1", 2),
        ],
        submeshes: vec![
            RawSubMesh {
                indices: ["position", "uv0", "normal", "tangent", "uv1"]
                    .map(|n| (n.to_string(), vec![]))
                    .to_vec(),
                extra: vec![],
            };
            parts
        ],
        extra: vec![],
    }
}

fn tri(m: &mut RawMesh, part: usize, p: [V3; 3], n: V3) {
    for p in p {
        let vals: [&[f32]; 5] = [
            &p,
            &[p[0] / 10.0, p[1] / 3.0],
            &n,
            &[1.0, 0.0, 0.0, 1.0],
            &[0.5, 0.5],
        ];
        for (k, v) in vals.iter().enumerate() {
            let id = m.attrs[k].push(v);
            m.submeshes[part].indices[k].1.push(id);
        }
    }
}

/// A sheet over x -10..10, y -1.4..1.4 in `n` strips, facing up (or down).
fn sheet(m: &mut RawMesh, part: usize, n: usize, z: impl Fn(f64) -> f64, up: bool) {
    for i in 0..n {
        let y = |k: usize| -1.4 + 2.8 * k as f64 / n as f64;
        let (y0, y1) = (y(i), y(i + 1));
        let v = |x: f64, y: f64| [x as f32, y as f32, z(y) as f32];
        let q = [v(-10., y0), v(10., y0), v(10., y1), v(-10., y1)];
        let nrm = [0.0, 0.0, if up { 1.0 } else { -1.0 }];
        for t in [[0, 1, 2], [0, 2, 3]] {
            let t = if up { t } else { [t[0], t[2], t[1]] };
            tri(m, part, t.map(|i| q[i]), nrm);
        }
    }
}

const MTL: &str = r#"function data() return {
    params = {
        map_albedo_opacity = { fragmentSamplers = { albedoOpacityTex = { fileName = "tex/body_alb.dds" } } },
        map_normal = { fragmentSamplers = { normalTex = { fileName = "tex/body_nrm.dds" } } },
        map_cblend_dirt_rust = { fragmentSamplers = { cblendDirtRustTex = { fileName = "tex/body_cbl.dds" } } },
    }, type = "PHYSICAL_NRML_MAP_CBLEND_DIRT" } end"#;

struct Train {
    _tmp: tempfile::TempDir,
    file: PathBuf,
    ws: Workspace,
    mdl: Mdl,
    cm: CutModel,
}

/// The body node is moved and mirrored, as converted models often are.
fn train() -> Train {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my_train");
    let v = root.join("content/vehicle/train/emu");
    for d in ["msh", "mat/tex"] {
        fs::create_dir_all(v.join(d)).unwrap();
    }
    fs::write(
        root.join("mod.json"),
        r#"{"modId":"my_train","revision":1}"#,
    )
    .unwrap();
    let write = |name: &str, m: &RawMesh| {
        let (t, b) = m.write();
        fs::write(v.join(format!("msh/{name}.msh")), t).unwrap();
        fs::write(v.join(format!("msh/{name}.msh.blob")), b).unwrap();
    };
    // Written 2 m too low; the node lifts it.
    let mut body = mesh(2);
    sheet(&mut body, 0, 14, |y| roof_z(y) - 2.0, true);
    sheet(&mut body, 0, 2, |_| -1.0, false);
    sheet(&mut body, 1, 2, |_| 1.75, false);
    write("body", &body);
    let mut far = mesh(1);
    sheet(&mut far, 0, 2, |y| roof_z(y) - 2.0, true);
    sheet(&mut far, 0, 2, |_| -1.0, false);
    write("body_far", &far);
    let mut panto = mesh(1);
    for x in [-0.5f32, 0.5] {
        let p = |dx: f32, y: f32| [x + dx, y, 4.3];
        tri(
            &mut panto,
            0,
            [p(0., -0.8), p(0.05, -0.8), p(0., 0.8)],
            [0., 0., 1.],
        );
    }
    write("panto", &panto);
    fs::write(v.join("mat/body.mtl"), MTL).unwrap();
    fs::write(v.join("mat/inside.mtl"), MTL).unwrap();
    let mirrored = "transf = { 1,0,0,0, 0,-1,0,0, 0,0,1,0, 0,0,2,1 }";
    let src = format!(
        r#"function data() return {{ version = 2, lods = {{
        {{ node = {{ name = "root", children = {{
            {{ name = "body", mesh = "msh/body.msh", {mirrored},
               materials = {{ "mat/body.mtl", "mat/inside.mtl", -- last
               }} }},
            {{ name = "pantograph", mesh = "msh/panto.msh", materials = {{ "mat/body.mtl" }} }},
        }} }}, visibleFrom = 0, visibleTo = 200 }},
        {{ node = {{ name = "body", mesh = "msh/body_far.msh", {mirrored},
            materials = {{ "mat/body.mtl" }} }}, visibleFrom = 200, visibleTo = 900 }},
    }} }} end"#
    );
    let file = v.join("emu.mdl");
    fs::write(&file, &src).unwrap();
    let ws = Workspace::new(&root);
    let mdl = Mdl::parse(src).unwrap();
    let cm = CutModel::load(&ws, &ModelLocation::find(&ws, &file), &mdl);
    assert!(cm.problems.is_empty(), "{:?}", cm.problems);
    Train {
        _tmp: tmp,
        file,
        ws,
        mdl,
        cm,
    }
}

const WELL: Well = Well {
    x: 1.0,
    y: 0.0,
    length: 3.0,
    width: 1.6,
    depth: 0.5,
};

fn area(t: &[V3; 3]) -> f64 {
    let c = cross(t);
    (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt() / 2.0
}

fn cross(t: &[V3; 3]) -> [f64; 3] {
    let d = |a: V3, b: V3| [0, 1, 2].map(|k| (b[k] - a[k]) as f64);
    let (u, v) = (d(t[0], t[1]), d(t[0], t[2]));
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

/// (triangle, its first corner's normal) of a cut mesh, in model space.
fn faces(t: &Train, lod: usize, mesh: usize, raw: &RawMesh, part: usize) -> Vec<([V3; 3], V3)> {
    let d = panwell::drawn(&t.cm.lods[lod][mesh], raw, part);
    d.positions
        .as_chunks::<3>()
        .0
        .iter()
        .zip(d.normals.as_chunks::<3>().0)
        .map(|(p, n)| (*p, n[0]))
        .collect()
}

#[test]
fn keeps_the_pantograph_and_cuts_roof_and_ceiling() {
    let t = train();
    let s = t.cm.survey(0, &WELL, &BTreeMap::new(), None).unwrap();
    let cut: Vec<(&str, bool)> = s
        .candidates
        .iter()
        .map(|c| (c.key.0.as_str(), c.cut))
        .collect();
    assert_eq!(cut, [("body", true), ("body", true), ("pantograph", false)]);
    assert_eq!(s.coverage, 1.0);
    assert!((s.roof_z - 4.0).abs() < 0.03, "{}", s.roof_z);
    // Off the end of the vehicle there's nothing to cut.
    let off = Well { x: 40.0, ..WELL };
    assert!(t.cm.survey(0, &off, &BTreeMap::new(), None).is_err());
}

#[test]
fn walls_and_floor_close_the_hole() {
    let t = train();
    let s = t.cm.survey(0, &WELL, &BTreeMap::new(), None).unwrap();
    for finish in [Finish::Own([60, 60, 60]), Finish::Roof] {
        let c = t.cm.cut(0, &WELL, &s, finish).unwrap();
        assert_eq!(c.meshes.len(), 1);
        assert!(c.open_edge < 1e-6);
        let (mi, raw) = &c.meshes[0];
        raw.check().unwrap();
        let parts = raw.submeshes.len();
        assert_eq!(parts, if finish == Finish::Roof { 2 } else { 3 });
        let all: Vec<([V3; 3], V3)> = (0..parts).flat_map(|p| faces(&t, 0, *mi, raw, p)).collect();

        // Nothing is left inside the box above its floor.
        let (lo, hi) = (WELL.lo(), WELL.hi());
        for (tri, _) in &all {
            let c = [0, 1, 2].map(|k| tri.iter().map(|p| p[k] as f64).sum::<f64>() / 3.0);
            let inside = c[0] > lo[0] + 1e-3
                && c[0] < hi[0] - 1e-3
                && c[1] > lo[1] + 1e-3
                && c[1] < hi[1] - 1e-3
                && c[2] > s.floor_z + 1e-3;
            assert!(!inside, "{tri:?}");
        }

        // The floor is whole, faces up, and the walls reach the curved roof.
        let floor: Vec<_> = all
            .iter()
            .filter(|(t, _)| t.iter().all(|p| (p[2] as f64 - s.floor_z).abs() < 1e-4))
            .collect();
        let sum: f64 = floor.iter().map(|(t, _)| area(t)).sum();
        assert!((sum - 4.8).abs() < 1e-3, "{sum}");
        assert!(floor.iter().all(|(_, n)| n[2] > 0.99));
        let on_wall = |x: f64, n0: f32| -> f64 {
            all.iter()
                .filter(|(t, n)| t.iter().all(|p| (p[0] as f64 - x).abs() < 1e-4) && n[0] == n0)
                .map(|(t, _)| area(t))
                .sum()
        };
        // Exactly the area under the faceted roof's edge, from floor to roof.
        let n = 4000;
        let facet = |y: f64| {
            let k = ((y + 1.4) / 0.2).floor();
            let (a, b) = (-1.4 + k * 0.2, -1.2 + k * 0.2);
            roof_z(a) + (roof_z(b) - roof_z(a)) * (y - a) / 0.2
        };
        let want: f64 = (0..n)
            .map(|i| -0.8 + 1.6 * (i as f64 + 0.5) / n as f64)
            .map(|y| (facet(y) - s.floor_z) * 1.6 / n as f64)
            .sum();
        for (x, n0) in [(lo[0], 1.0), (hi[0], -1.0)] {
            let got = on_wall(x, n0);
            assert!((got - want).abs() < 1e-3, "{got} {want}");
        }

        // Every triangle with area is wound to match its normal, like the roof's
        // own once the mirrored node has turned them round.
        for (t, n) in all.iter().filter(|(t, _)| area(t) > 1e-6) {
            let c = cross(t);
            let d = (0..3).map(|k| c[k] * n[k] as f64).sum::<f64>();
            assert!(d < 0.0, "{t:?} {n:?}");
        }
    }
}

#[test]
fn roof_outside_the_well_is_untouched() {
    let t = train();
    let s = t.cm.survey(0, &WELL, &BTreeMap::new(), None).unwrap();
    let c = t.cm.cut(0, &WELL, &s, Finish::Own([60; 3])).unwrap();
    let (mi, raw) = &c.meshes[0];
    let flat = |raw: &RawMesh| -> f64 {
        faces(&t, 0, *mi, raw, 0)
            .iter()
            .filter(|(t, _)| t[0][2] > 3.0)
            .map(|(t, _)| cross(t)[2].abs() / 2.0)
            .sum()
    };
    let before = flat(&t.cm.lods[0][*mi].raw);
    assert!((before - flat(raw) - 4.8).abs() < 1e-3);
    // New corners carry the texture coordinates of the place they're at.
    let d = panwell::drawn(&t.cm.lods[0][*mi], raw, 0);
    for (p, uv) in d.positions.iter().zip(&d.uvs) {
        assert!((uv[0] - p[0] / 10.0).abs() < 1e-5 && (uv[1] + p[1] / 3.0).abs() < 1e-5);
    }
}

fn write_all(files: &[(PathBuf, Vec<u8>)]) {
    for (p, b) in files {
        assert!(!p.exists(), "{} would be overwritten", p.display());
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b).unwrap();
    }
}

fn request(finish: Finish) -> Request {
    Request {
        well: WELL,
        choices: BTreeMap::new(),
        finish,
        lod: 0,
        every_lod: true,
    }
}

fn names(files: &[(PathBuf, Vec<u8>)], dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = files
        .iter()
        .map(|(p, _)| {
            let rel = p.strip_prefix(dir).unwrap();
            // Windows shows some of the separators as backslashes.
            rel.display().to_string().replace('\\', "/")
        })
        .collect();
    v.sort();
    v
}

#[test]
fn new_files_have_short_lowercase_names() {
    let t = train();
    let file = t.file.with_file_name("BR Class-66_DBS Cargo_Copy.mdl");
    fs::rename(&t.file, &file).unwrap();
    let loc = ModelLocation::find(&t.ws, &file);
    let r = request(Finish::Own([70, 72, 75]));
    let p = panwell::plan(&t.ws, &loc, &t.mdl, &t.cm, &r).unwrap();
    let names = names(&p.files, file.parent().unwrap());
    assert!(names.contains(&"mat/tex/br_class_66_dbs_panwell_alb.dds".to_string()));
    for n in &names {
        let own = n.rsplit('/').next().unwrap();
        assert!(own.starts_with("br_class_66_dbs_panwell"), "{n}");
    }
    assert!(p.mdl_text.contains("msh/br_class_66_dbs_panwell_0.msh"));
}

#[test]
fn writes_new_files_and_the_result_loads() {
    let t = train();
    let dir = t.file.parent().unwrap().to_path_buf();
    let loc = ModelLocation::find(&t.ws, &t.file);
    let p = panwell::plan(
        &t.ws,
        &loc,
        &t.mdl,
        &t.cm,
        &request(Finish::Own([70, 72, 75])),
    )
    .unwrap();
    assert_eq!(p.cut_lods, [0, 1]);
    assert!(p.notes.is_empty(), "{:?}", p.notes);
    assert_eq!(
        names(&p.files, &dir),
        [
            "mat/emu_panwell.mtl",
            "mat/tex/emu_panwell_alb.dds",
            "mat/tex/emu_panwell_cblend.dds",
            "mat/tex/emu_panwell_nrm.tga",
            "msh/emu_panwell_0.msh",
            "msh/emu_panwell_0.msh.blob",
            "msh/emu_panwell_1.msh",
            "msh/emu_panwell_1.msh.blob",
        ]
    );
    write_all(&p.files);
    fs::write(&t.file, &p.mdl_text).unwrap();
    let mdl = Mdl::parse(p.mdl_text.clone()).unwrap();
    let body = &mdl.placed_nodes(0)[0];
    assert_eq!(
        body.materials,
        ["mat/body.mtl", "mat/inside.mtl", "mat/emu_panwell.mtl"]
    );
    assert!(p.mdl_text.contains("-- last"));
    for lod in 0..2 {
        let sc = scene::build(&t.ws, &loc, &mdl, lod);
        let bad: Vec<_> = sc
            .problems
            .iter()
            .filter(|e| e.contains("mesh") || e.contains("material(s)") || e.contains("panwell"))
            .collect();
        assert!(bad.is_empty(), "{bad:?}");
        let well = sc
            .materials
            .iter()
            .find(|m| m.path == "mat/emu_panwell.mtl")
            .unwrap();
        assert_eq!(well.kind.as_deref(), Some("PHYSICAL_NRML_MAP_CBLEND_DIRT"));
        assert!(sc.textures.contains_key(well.albedo.as_ref().unwrap()));
    }

    // Undo takes the new files away again, blobs and pictures included.
    let done = fileops::Done::written(
        "cut".into(),
        vec![(
            t.file.clone(),
            Some(t.mdl.file.src.clone()),
            p.mdl_text.clone(),
        )],
    )
    .with_created(p.files.clone());
    fileops::undo(&done, &dir.join("backup"), vec![]).unwrap();
    assert_eq!(fs::read_to_string(&t.file).unwrap(), t.mdl.file.src);
    assert!(p.files.iter().all(|(f, _)| !f.exists()));
    write_all(&p.files);
    fs::write(&t.file, &p.mdl_text).unwrap();

    // A second well goes in the same roof, in files of its own.
    let cm = CutModel::load(&t.ws, &loc, &mdl);
    let mut r = request(Finish::Roof);
    r.well.x = -5.0;
    let p2 = panwell::plan(&t.ws, &loc, &mdl, &cm, &r).unwrap();
    assert_eq!(p2.files.len(), 4);
    write_all(&p2.files);
    assert!(p2.mdl_text.contains("msh/emu_panwell2_0.msh"));
    let mdl = Mdl::parse(p2.mdl_text).unwrap();
    assert_eq!(mdl.placed_nodes(0)[0].materials.len(), 3);
}

#[test]
fn a_part_can_be_kept_or_cut_by_hand() {
    let t = train();
    let key = |k: usize| t.cm.lods[0][0].key(k);
    let only_roof = BTreeMap::from([(key(1), false)]);
    let s = t.cm.survey(0, &WELL, &only_roof, None).unwrap();
    let c = t.cm.cut(0, &WELL, &s, Finish::Roof).unwrap();
    let old = &t.cm.lods[0][0].raw;
    assert_eq!(c.meshes[0].1.submeshes[1], old.submeshes[1]);
    assert!(msh::blob_path("a.msh").ends_with(".blob"));
}

/// The well is as plain as a hand-made one: a floor of two triangles, walls that
/// only have the corners of the roof above them, and no slivers fanning out
/// across the roof.
#[test]
fn the_cut_is_tidy() {
    let t = train();
    let s = t.cm.survey(0, &WELL, &BTreeMap::new(), None).unwrap();
    let c = t.cm.cut(0, &WELL, &s, Finish::Own([60; 3])).unwrap();
    let (mi, raw) = &c.meshes[0];
    let well = faces(&t, 0, *mi, raw, 2);
    let up = well.iter().filter(|(_, n)| n[2] > 0.99).count();
    assert_eq!(up, 2, "floor");
    // The sides run along one strip of roof but cross its diagonal.
    let side = well.iter().filter(|(_, n)| n[1].abs() > 0.99).count();
    assert!(side <= 2 * 4, "{side} triangles in the sides");
    // Eight strips over each end, each with a diagonal that may cross it.
    let end = well.iter().filter(|(_, n)| n[0].abs() > 0.99).count();
    assert!(end <= 2 * 17, "{end} triangles in the ends");
    // Around the well: every long strip becomes a few pieces, not a fan.
    let old = t.cm.lods[0][*mi].raw.submeshes[0].indices[0].1.len() / 3;
    let new = raw.submeshes[0].indices[0].1.len() / 3;
    assert!(new <= old + 16 * 5, "{old} triangles became {new}");
    // Corners are shared, not repeated for every triangle.
    let p = &raw.attrs[0];
    let added = &p.data[t.cm.lods[0][*mi].raw.attrs[0].data.len()..];
    let mut seen: Vec<[u32; 3]> = added
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| p.map(f32::to_bits))
        .collect();
    let all = seen.len();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), all);
}

/// Small parts on the roof go with it, and what stands on it stays.
#[test]
fn small_parts_lying_on_the_roof_are_cut_too() {
    let flat = |z: f32, size: f32| {
        let mut m = mesh(1);
        let q = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| [x * size, y * size, z]);
        tri(&mut m, 0, [q[0], q[1], q[2]], [0., 0., 1.]);
        tri(&mut m, 0, [q[0], q[2], q[3]], [0., 0., 1.]);
        m
    };
    let node = |name: &str, i: usize, m: RawMesh| {
        NodeMesh::new(
            i,
            name.into(),
            format!("{name}.msh"),
            format!("{name}.msh").into(),
            tpf3_formats::mdl::IDENTITY,
            std::sync::Arc::new(m),
            vec!["a.mtl".into()],
        )
        .unwrap()
    };
    let cm = CutModel {
        lods: vec![vec![
            node("body", 0, flat(4.0, 10.0)),
            node("grille", 1, flat(4.03, 0.2)),
            node("chimney", 2, flat(4.5, 0.2)),
            node("panto_foot", 3, flat(4.05, 0.2)),
            node("wheels", 4, flat(0.0, 1.0)),
        ]],
        problems: vec![],
    };
    let well = Well { x: 0.0, ..WELL };
    let s = cm.survey(0, &well, &BTreeMap::new(), None).unwrap();
    let cut: Vec<(&str, bool)> = s
        .candidates
        .iter()
        .map(|c| (c.key.0.as_str(), c.cut))
        .collect();
    assert_eq!(
        cut,
        [
            ("body", true),
            ("grille", true),
            ("chimney", false),
            ("panto_foot", false)
        ]
    );
}

/// Every edge of the closed-up roof is shared by two triangles, corner for
/// corner, except along the roof's own outer edge. A corner in the middle of a
/// neighbour's edge would show as pinholes in game.
#[test]
fn no_pinholes() {
    let t = train();
    // The ceiling is left alone, so roof, walls and floor are one surface.
    let choices = BTreeMap::from([(t.cm.lods[0][0].key(1), false)]);
    for (x, y, finish) in [
        (1.0, 0.0, Finish::Own([60; 3])),
        (1.37, 0.21, Finish::Own([60; 3])),
        (-2.123, -0.17, Finish::Roof),
        // An edge exactly on one of the roof's own.
        (0.0, 0.2, Finish::Roof),
    ] {
        let well = Well { x, y, ..WELL };
        let s = t.cm.survey(0, &well, &choices, None).unwrap();
        let c = t.cm.cut(0, &well, &s, finish).unwrap();
        let (mi, raw) = &c.meshes[0];
        let mut edges: BTreeMap<[[u32; 3]; 2], i32> = BTreeMap::new();
        for part in [0, 2] {
            if part == 2 && finish == Finish::Roof {
                continue;
            }
            for (tri, _) in faces(&t, 0, *mi, raw, part) {
                if tri.iter().all(|p| p[2] < 2.9) || area(&tri) < 1e-9 {
                    continue;
                }
                let k = tri.map(|p| p.map(|v| (v + 0.0).to_bits()));
                for i in 0..3 {
                    let (a, b) = (k[i], k[(i + 1) % 3]);
                    *edges
                        .entry(if a < b { [a, b] } else { [b, a] })
                        .or_default() += 1;
                }
            }
        }
        for ([a, b], n) in edges {
            let [a, b] = [a, b].map(|p| p.map(f32::from_bits));
            let outer = (a[0] == b[0] && a[0].abs() == 10.0)
                || (a[1] == b[1] && (a[1].abs() - 1.4).abs() < 1e-5);
            assert!(
                n == 2 || outer,
                "{a:?} - {b:?} used {n} time(s), well {well:?}"
            );
        }
    }
}

/// A finely divided roof is cut quickly enough to follow the mouse. (It once
/// took 18 seconds; the limit is loose for slow test machines.)
#[test]
fn a_dense_roof_cuts_quickly() {
    let mut m = mesh(1);
    let at = |i: usize, j: usize| {
        let (x, y) = (-10.0 + i as f64 * 0.05, -1.4 + j as f64 * 0.028);
        [x as f32, y as f32, roof_z(y) as f32]
    };
    for i in 0..400 {
        for j in 0..100 {
            let q = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
            tri(&mut m, 0, [q[0], q[1], q[2]], [0., 0., 1.]);
            tri(&mut m, 0, [q[0], q[2], q[3]], [0., 0., 1.]);
        }
    }
    tri(
        &mut m,
        0,
        [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
        [0., 0., 1.],
    );
    let node = NodeMesh::new(
        0,
        "body".into(),
        "b.msh".into(),
        "b.msh".into(),
        tpf3_formats::mdl::IDENTITY,
        std::sync::Arc::new(m),
        vec!["a.mtl".into()],
    )
    .unwrap();
    let cm = CutModel {
        lods: vec![vec![node]],
        problems: vec![],
    };
    let start = std::time::Instant::now();
    let s = cm.survey(0, &WELL, &BTreeMap::new(), None).unwrap();
    let c = cm.cut(0, &WELL, &s, Finish::Roof).unwrap();
    assert!(c.removed_triangles > 6000);
    let took = start.elapsed();
    println!("{took:?}");
    assert!(took.as_secs() < 5, "{took:?}");
}

/// A roof material the well can't copy gets a plain one the game accepts, and wells
/// from before that was right can be mended, keeping what was painted on them.
#[test]
fn a_plain_material_names_its_colour_as_solid_types_do() {
    let t = train();
    let dir = t.file.parent().unwrap().to_path_buf();
    let loc = ModelLocation::find(&t.ws, &t.file);
    // As in converted TPF2 mods.
    fs::write(
        dir.join("mat/body.mtl"),
        r#"function data() return { params = { map_color = { fileName = "vehicle/a.tga" } }, type = "PHYSICAL" } end"#,
    )
    .unwrap();
    let p = panwell::plan(
        &t.ws,
        &loc,
        &t.mdl,
        &t.cm,
        &request(Finish::Own([70, 72, 75])),
    )
    .unwrap();
    assert_eq!(p.notes.len(), 1);
    write_all(&p.files);
    let mdl = Mdl::parse(p.mdl_text.clone()).unwrap();
    let mtl = dir.join("mat/emu_panwell.mtl");
    let check = || {
        let m = Mtl::parse(fs::read_to_string(&mtl).unwrap()).unwrap();
        assert_eq!(m.material_type(), Some("PHYSICAL"));
        let maps: Vec<_> = m.textures().into_iter().map(|t| (t.map, t.path)).collect();
        assert_eq!(
            maps,
            [
                ("map_albedo", "tex/emu_panwell_alb.dds"),
                ("map_metal_gloss_ao", "tex/emu_panwell_mga.dds"),
            ]
            .map(|(a, b)| (a.to_string(), b.to_string()))
        );
        assert!(maps.iter().all(|(_, f)| dir.join("mat").join(f).is_file()));
        assert!(panwell::broken_materials(&t.ws, &loc, &mdl).is_empty());
    };
    check();

    // What 0.5.25 wrote, with the colour painted red since.
    let red = Rgba {
        width: 16,
        height: 16,
        pixels: [200, 0, 0, 255].repeat(256),
    };
    for k in ["alb", "mga"] {
        fs::remove_file(dir.join(format!("mat/tex/emu_panwell_{k}.dds"))).unwrap();
        fs::write(
            dir.join(format!("mat/tex/emu_panwell_{k}.tga")),
            encode_tga(&red),
        )
        .unwrap();
    }
    fs::write(&mtl, r#"function data() return { params = { map_albedo_opacity = { fragmentSamplers = { albedoOpacityTex = { fileName = "tex/emu_panwell_alb.tga" } } } }, type = "PHYSICAL_NRML_MAP" } end"#).unwrap();
    let broken = panwell::broken_materials(&t.ws, &loc, &mdl);
    assert_eq!(broken, std::slice::from_ref(&mtl));
    let m = panwell::mend(&broken).unwrap();
    write_all(&m.files);
    fs::write(&m.materials[0].0, &m.materials[0].2).unwrap();
    check();
    let (img, _) = texture::load(&dir.join("mat/tex/emu_panwell_alb.dds")).unwrap();
    assert!(img.pixels[0] > 180 && img.pixels[1] < 20);
}
