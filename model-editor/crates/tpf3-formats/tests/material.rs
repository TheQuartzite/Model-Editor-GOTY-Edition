//! Changing a material's type, its textures and settings, and reading the types
//! from (made-up copies of) the game's own files.

use std::fs;
use std::path::PathBuf;

use tpf3_formats::material::{
    self, setting, Catalog, Group, Known, Template, TypeInfo, SETTINGS, TEMPLATES,
};
use tpf3_formats::mtl::Mtl;
use tpf3_formats::path::{Resolved, Scope};
use tpf3_formats::workspace::Workspace;

const BODY: &str = r#"function data()
return {
	-- The body.
	order = 0,
	params = {
		map_albedo = {
			fragmentSamplers = {
				albedoTex = { fileName = "tex/body_alb.dds", type = "TWOD", wrapS = "CLAMP_TO_EDGE", },
			},
		},
		map_metal_gloss_ao = { fragmentSamplers = { metalGlossAoTex = { fileName = "tex/body_mga.dds", }, }, },
		map_normal = { fragmentSamplers = { normalTex = { fileName = "tex/body_nrm.dds", redGreen = true, }, }, }, -- detail
		two_sided = { fragmentProperties = { { twoSided = true, }, }, },
	},
	type = "PHYSICAL_NRML_MAP",
}
end
"#;

fn maps(src: &str) -> Vec<(String, String, String)> {
    let mut v: Vec<_> = Mtl::parse(src)
        .unwrap()
        .textures()
        .into_iter()
        .map(|t| (t.map, t.sampler, t.path))
        .collect();
    v.sort();
    v
}

fn to(src: &str, original: &str, name: &str) -> String {
    let c = Catalog::default();
    let out = material::change_type(src, original, c.get(name).unwrap(), &c).unwrap();
    assert_eq!(
        Mtl::parse(out.as_str()).unwrap().material_type(),
        Some(name)
    );
    out
}

#[test]
fn glass_reads_its_colour_from_another_slot() {
    let glass = to(BODY, BODY, "PHYS_TRANSPARENT");
    assert_eq!(
        maps(&glass),
        [
            ("map_albedo_opacity", "albedoOpacityTex", "tex/body_alb.dds"),
            ("map_metal_gloss_ao", "metalGlossAoTex", "tex/body_mga.dds"),
        ]
        .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
    );
    // The texture's options, the settings and the comments stay.
    assert!(glass.contains("CLAMP_TO_EDGE") && glass.contains("-- The body."));
    assert!(glass.contains("twoSided = true"));
}

#[test]
fn trying_types_loses_nothing() {
    let glass = to(BODY, BODY, "PHYS_TRANSPARENT");
    let back = to(&glass, BODY, "PHYSICAL_NRML_MAP");
    assert_eq!(maps(&back), maps(BODY));
    assert!(back.contains("redGreen = true"));
    // Every type can be reached from every other.
    let c = Catalog::default();
    for a in &c.types {
        let s = to(BODY, BODY, &a.name);
        for m in maps(&s) {
            assert!(a.takes(&m.0), "{} keeps {}", a.name, m.0);
        }
        assert_eq!(
            maps(&to(&s, BODY, "PHYSICAL_NRML_MAP")),
            maps(BODY),
            "{}",
            a.name
        );
    }
}

#[test]
fn a_texture_chosen_meanwhile_is_kept_and_a_cleared_one_stays_away() {
    let c = Catalog::default();
    let glass = to(BODY, BODY, "PHYS_TRANSPARENT");
    let glass = material::set_texture(&glass, "map_albedo_opacity", "tex/new.dds", &c).unwrap();
    let back = to(&glass, BODY, "PHYSICAL_NRML_MAP");
    assert_eq!(maps(&back)[0].2, "tex/new.dds");
    let cleared = material::remove_param(BODY, "map_normal").unwrap();
    let next = to(&cleared, BODY, "PHYSICAL_NRML_MAP_CBLEND");
    assert!(!maps(&next).iter().any(|m| m.0 == "map_normal"));
}

#[test]
fn settings_are_written_the_way_the_game_does() {
    let s = setting("alpha_test").unwrap();
    let out = material::set_value(BODY, s, "cutout", Some("true")).unwrap();
    let flat: String = out.split_whitespace().collect();
    assert!(
        flat.contains("alpha_test={fragmentProperties={{cutout=true,},},}"),
        "{out}"
    );
    let m = Mtl::parse(out.as_str()).unwrap();
    assert!(material::value(&m, "alpha_test", "cutout").is_some());
    // Taking the only value out takes the setting out.
    let gone = material::set_value(&out, s, "cutout", None).unwrap();
    assert!(!gone.contains("alpha_test"));
    let fade = setting("fade_out_range").unwrap();
    let out = material::set_value(BODY, fade, "fadeOutEndDist", Some("500")).unwrap();
    assert!(out.contains("vertexProperties"));
    // A second value joins the first, also in the flat form some mods use.
    let two = setting("two_sided").unwrap();
    for src in [
        BODY.to_string(),
        BODY.replace("{ { twoSided = true, }, }", "{ twoSided = true }"),
    ] {
        let out = material::set_value(&src, two, "flipNormal", Some("true")).unwrap();
        let m = Mtl::parse(out.as_str()).unwrap();
        assert!(material::value(&m, "two_sided", "flipNormal").is_some());
        assert!(material::value(&m, "two_sided", "twoSided").is_some());
        assert_eq!(out.matches("two_sided").count(), 1);
    }
}

#[test]
fn every_setting_can_be_written_into_a_new_material() {
    let c = Catalog::default();
    for t in &c.types {
        let mut s = material::blank(&t.name);
        for m in &t.maps {
            s = material::set_texture(&s, m, "tex/a.dds", &c).unwrap();
        }
        for set in SETTINGS.iter().filter(|x| t.takes_setting(x.name)) {
            for f in set.fields {
                s = material::set_value(&s, set, f.key, Some("1")).unwrap();
            }
        }
        let m = Mtl::parse(s.as_str()).unwrap();
        assert_eq!(m.textures().len(), t.maps.len(), "{s}");
        assert_eq!(material::unused(&m, t), Vec::<String>::new());
        assert!(t.about().ends_with('.'));
    }
}

#[test]
fn texture_options() {
    let m = Mtl::parse(BODY).unwrap();
    assert_eq!(
        material::texture_option(&m, "map_normal", "redGreen").as_deref(),
        Some("true")
    );
    let out = material::set_texture_option(BODY, "map_normal", "redGreen", None).unwrap();
    assert!(!out.contains("redGreen"));
    let c = Catalog::default();
    let out = material::set_texture(BODY, "map_id", "tex/id.tga", &c).unwrap();
    let m = Mtl::parse(out.as_str()).unwrap();
    assert_eq!(
        material::texture_option(&m, "map_id", "minFilter").as_deref(),
        Some("\"NEAREST\"")
    );
}

#[test]
fn tf2_layout_is_kept() {
    let src = r#"function data() return { params = {
        map_albedo = { fileName = "vehicle/x.dds", type = "TWOD" },
    }, type = "PHYSICAL" } end"#;
    let c = Catalog::default();
    let out = to(src, src, "PHYS_TRANSPARENT");
    let out = material::set_texture(&out, "map_metal_gloss_ao", "vehicle/m.dds", &c).unwrap();
    assert_eq!(maps(&out).len(), 2);
    assert!(!out.contains("fragmentSamplers"));
}

#[test]
fn copies_keep_their_textures() {
    let at = |s: Scope, p: &str| Resolved {
        scope: s,
        content_path: p.into(),
    };
    let out = material::text_for_copy(
        BODY,
        &at(Scope::BaseGame, "vehicle/bus/mat/body.mtl"),
        &at(Scope::Current, "vehicle/mine/mat/new.mtl"),
    )
    .unwrap();
    assert_eq!(maps(&out)[0].2, "::/vehicle/bus/mat/tex/body_alb.dds");
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tpf3-material-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    d
}

#[test]
fn the_games_own_files_win() {
    let d = temp("game");
    let r = d.join("game/base/content/rendering");
    fs::create_dir_all(r.join("properties")).unwrap();
    fs::create_dir_all(d.join("mod/content/a")).unwrap();
    let mat = |maps: &str| {
        format!("function data() return {{ needsTangentVertexAttrib = true, prefix = \"X\", properties = {{ {maps} }}, order = 10 }} end")
    };
    fs::write(
        r.join("physical_op.mat.lua"),
        mat(r#"{ name = "map_albedo", id = "properties/map_albedo.prop" }, { name = "map_op_1", id = "x" }, { name = "texcoord_scale", id = "x" }"#),
    )
    .unwrap();
    fs::write(
        r.join("phys_transparent_new.mat.lua"),
        mat(r#"{ name = "map_albedo_opacity", id = "x" }"#),
    )
    .unwrap();
    fs::write(
        r.join("properties/map_op_1.prop.lua"),
        "function data() return { params = { { id = \"operationOneTex\", type = \"SAMPLER\" } } } end",
    )
    .unwrap();
    // Learned from a material, as no property file names it.
    fs::write(
        d.join("mod/content/a/b.mtl"),
        r#"function data() return { params = { map_lgt = { fragmentSamplers = { lightTex = { fileName = "l.dds" } } } }, type = "X" } end"#,
    )
    .unwrap();
    let mut ws = Workspace::new(d.join("mod"));
    assert!(ws.set_game_dir(&d.join("game")));
    let c = Catalog::load(&ws);
    assert_eq!(c.from_game, 2);
    let op: &TypeInfo = c.get("PHYSICAL_OP").unwrap();
    assert_eq!(op.maps, ["map_albedo", "map_op_1"]);
    assert!(op.takes_setting("texcoord_scale") && !op.takes_setting("operation_1"));
    assert_eq!(op.needs_tangent, Some(true));
    assert_eq!(
        c.get("PHYS_TRANSPARENT_NEW").unwrap().group,
        Group::SeeThrough
    );
    assert_eq!(
        c.sampler("map_op_1"),
        ("operationOneTex".into(), Known::Yes)
    );
    assert_eq!(c.sampler("map_lgt"), ("lightTex".into(), Known::Yes));
    assert_eq!(
        c.sampler("map_dirt_normal"),
        ("dirtNormalTex".into(), Known::Guess)
    );
    let _ = fs::remove_dir_all(&d);
}

/// The list the game's own Materials Editor shows for this type.
#[test]
fn a_transparent_dirt_material_takes_what_the_game_shows() {
    let c = Catalog::default();
    let t = c.get("PHYS_TRANSPARENT_NRML_MAP_CBLEND_DIRT").unwrap();
    let ours: Vec<&str> = SETTINGS
        .iter()
        .map(|s| s.name)
        .filter(|s| t.takes_setting(s))
        .collect();
    let game = [
        "albedo_scale",
        "alpha_scale",
        "alpha_test",
        "color_blend",
        "dirt_rust",
        "fade_out_range",
        "light_receiver",
        "normal_scale",
        "polygon_offset",
        "tex_animation",
        "two_sided",
    ];
    assert_eq!(ours, game);
    let mut maps = t.maps.clone();
    maps.sort();
    let game = [
        "map_albedo_opacity",
        "map_cblend_dirt_rust",
        "map_dirt",
        "map_dirt_normal",
        "map_metal_gloss_ao",
        "map_normal",
        "map_rust",
        "map_rust_normal",
    ];
    assert_eq!(maps, game);
}

#[test]
fn numbers_of_settings() {
    let s = setting("albedo_scale").unwrap();
    let get = |src: &str| {
        let m = Mtl::parse(src).unwrap();
        material::numbers(&m, "albedo_scale", "albedoScale")
    };
    assert_eq!(get(BODY), Some(vec![1.0; 3]));
    let out = material::set_value(BODY, s, "albedoScale", Some("{ 1.5, 127.5/255, 2 }")).unwrap();
    assert_eq!(get(&out), Some(vec![1.5, 0.5, 2.0]));
    let m = Mtl::parse(BODY).unwrap();
    assert_eq!(material::numbers(&m, "dirt_rust", "age"), None);
    for s in SETTINGS {
        for f in s.fields {
            let written = [Some(f.default), material::example(s.name, f.key)];
            for t in written.into_iter().flatten().filter(|t| !t.is_empty()) {
                assert!(
                    matches!(t, "true" | "false") || material::numbers_in(t).is_some(),
                    "{} {t}",
                    f.key
                );
            }
        }
    }
}

#[test]
fn a_parameter_can_be_put_back() {
    let c = Catalog::default();
    let read = |s: &str| Mtl::parse(s).unwrap();
    let changed = material::set_texture(BODY, "map_normal", "tex/other.dds", &c).unwrap();
    assert!(!material::same_param(
        &read(BODY),
        &read(&changed),
        "map_normal"
    ));
    let back = material::restore_param(&changed, BODY, "map_normal").unwrap();
    assert_eq!(maps(&back), maps(BODY));
    let added = material::set_texture(BODY, "map_op_1", "tex/op.dds", &c).unwrap();
    let back = material::restore_param(&added, BODY, "map_op_1").unwrap();
    assert_eq!(maps(&back), maps(BODY));
}

#[test]
fn the_games_templates() {
    for t in TEMPLATES {
        let s = setting(t.setting).unwrap();
        for (key, _) in t.values {
            assert!(s.fields.iter().any(|f| f.key == *key), "{key}");
        }
        assert!(!t.matches(&Mtl::parse(BODY).unwrap()));
        let out = t.apply(BODY).unwrap();
        let m = Mtl::parse(out.as_str()).unwrap();
        let fits: Vec<_> = Template::of(t.setting)
            .into_iter()
            .filter(|t| t.matches(&m))
            .map(|t| t.name)
            .collect();
        assert_eq!(fits, [t.name], "{out}");
    }
}

#[test]
fn four_masks_take_a_list_of_colours() {
    let c = Catalog::default();
    assert_eq!(c.get("PHYSICAL_NRML_MAP_CBLEND4").unwrap().masks(), 4);
    let s = setting("color_blend").unwrap();
    let list = "{ { 0.1, 0.2, 0.3 }, { 1, 127.5/255, 0 } }";
    let out = material::set_value(BODY, s, "colors", Some(list)).unwrap();
    let m = Mtl::parse(out.as_str()).unwrap();
    assert_eq!(
        material::colours(&m, "color_blend", "colors"),
        Some(vec![[0.1, 0.2, 0.3], [1.0, 0.5, 0.0]])
    );
    // The game's name for the overlay textures ends in a number.
    let out = material::set_texture(BODY, "map_op_1", "tex/a.dds", &c).unwrap();
    assert!(out.contains("opTex1"));
}
