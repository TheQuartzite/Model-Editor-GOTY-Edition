//! `.mtl` material files: the material type and the textures it uses.

use crate::lua::{Edits, LuaFile, ParseError, Span, Table};

#[derive(Debug, Clone)]
pub struct Mtl {
    pub file: LuaFile,
}

/// One texture a material uses.
#[derive(Debug, Clone, PartialEq)]
pub struct TextureRef {
    /// The parameter name, e.g. `map_albedo_opacity`.
    pub map: String,
    /// The sampler inside it, e.g. `albedoOpacityTex`.
    pub sampler: String,
    pub path: String,
    pub span: Span,
}

/// Material types listed in the official TPF3 docs (Models and assets → material
/// types). The game knows more than these, so an unknown type is only worth a
/// note, not an error.
pub const KNOWN_TYPES: &[&str] = &[
    "PHYSICAL",
    "PHYSICAL_OP",
    "PHYSICAL_NRML_MAP",
    "PHYSICAL_NRML_MAP_CBLEND",
    "PHYSICAL_NRML_MAP_CBLEND_DIRT",
    "PHYSICAL_NRML_MAP_OP",
    "PHYSICAL_NRML_MAP_CBLEND_OP",
    "PHYSICAL_NRML_MAP_UV1_AO",
    "PHYSICAL_NRML_MAP_OP_UV1_AO",
    "PHYSICAL_NRML_MAP_OP_UV1_AO_MASK",
    "PHYSICAL_NRML_MAP_OP_DIRT_UV1_AO_MASK_DIRT_MASK",
    "PHYS_TRANSPARENT",
    "PHYS_TRANSPARENT_OP",
    "PHYS_TRANSPARENT_UV1_OP",
    "PHYS_TRANSPARENT_NRML_MAP",
    "PHYS_TRANSPARENT_NRML_MAP_OP",
    "PHYS_TRANSPARENT_NRML_MAP_SMOOTH_LOD",
    "PHYS_TRANSPARENT_NRML_MAP_UV1_OP",
    "PHYS_TRANSPARENT_NRML_MAP_UV1_OP_SMOOTH_LOD",
    "PHYS_TRANSPARENT_NRML_MAP_CBLEND",
    "PHYS_TRANSPARENT_NRML_MAP_CBLEND_DIRT",
    "PHYSICAL_NRML_MAP_LIGHT",
    "PHYSICAL_NRML_MAP_OP_LIGHT",
    "PHYSICAL_NRML_MAP_OP_UV1_AO_LIGHT",
    "PHYSICAL_NRML_MAP_OP_UV1_AO_MASK_LIGHT",
    "PHYSICAL_NRML_MAP_OP_UV1_LIGHT",
    "PHYS_TRANSPARENT_NRML_MAP_LIGHT",
    "PHYS_TRANSPARENT_NRML_MAP_OP_UV1_AO_MASK_LIGHT",
    "SKINNING_TEXTURED",
    "SKINNING_EMISSIVE",
    "SKINNING_PHYS_CBLEND4",
    "SKINNING_PHYS_NRML_MAP",
    "SKINNING_PHYS_NRML_MAP_OP",
    "SKINNING_PHYS_NRML_MAP_CBLEND4",
    "SKINNING_PHYS_NRML_MAP_CBLEND_DIRT",
    "SKINNING_PHYS_TRANSPARENT_NRML_MAP",
    "SKINNING_PHYS_TRANSPARENT_NRML_MAP_OP",
    "SKINNING_PHYS_TRANSPARENT_NRML_MAP_CBLEND4",
    "SKINNING_PHYS_TRANSPARENT_NRML_MAP_CBLEND_DIRT",
    "EMISSIVE",
    "BILLBOARD",
    "BILLBOARD_MULTI",
    "LEAF_CARD",
    "PHYSICAL_GLOSS_ONLY",
    "PHYSICAL_OP_GLOSS_ONLY",
];

/// Skinned material types (`SKINNING_*`) need a mesh with joint weights.
pub fn type_is_skinned(t: &str) -> bool {
    t.starts_with("SKINNING")
}

/// `_UV1_` material types need a mesh with a second UV set (`uv1`).
pub fn type_needs_uv1(t: &str) -> bool {
    t.split('_').any(|p| p == "UV1")
}

/// The four maps a repaint normally changes, per the TPF3 repaint guide.
pub const REPAINT_MAPS: &[&str] = &[
    "map_albedo_opacity",
    "map_normal",
    "map_metal_gloss_ao",
    "map_cblend_dirt_rust",
];

/// Plain-language name for a texture map parameter.
pub fn friendly_map_name(map: &str) -> &str {
    match map {
        "map_albedo_opacity" => "Base colour + opacity",
        "map_albedo" => "Base colour",
        "map_albedo_gloss" => "Base colour + gloss",
        "map_normal" => "Normal (surface detail)",
        "map_metal_gloss_ao" => "Metal / gloss / AO",
        "map_cblend_dirt_rust" => "Recolour mask + dirt + rust",
        "map_cblend" => "Recolour mask",
        "map_dirt" => "Dirt",
        "map_rust" => "Rust",
        "map_ao" => "Ambient occlusion",
        "map_emissive" => "Glow (emissive)",
        "map_color_alpha" => "Colour + alpha",
        "map_op_1" | "map_op_2" => "Overlay",
        "map_id" => "ID map",
        "map_lgt" => "Light map",
        other => other,
    }
}

impl Mtl {
    pub fn parse(src: impl Into<String>) -> Result<Self, ParseError> {
        Ok(Mtl {
            file: LuaFile::parse(src)?,
        })
    }

    pub fn table(&self) -> &Table {
        self.file.table()
    }

    pub fn material_type(&self) -> Option<&str> {
        self.table().get_str("type")
    }

    pub fn is_known_type(&self) -> bool {
        self.material_type()
            .is_some_and(|t| KNOWN_TYPES.contains(&t))
    }

    /// Every `fileName` under `params.<map>.fragmentSamplers.<sampler>`.
    pub fn textures(&self) -> Vec<TextureRef> {
        let mut out = Vec::new();
        let Some(params) = self.table().get_table("params") else {
            return out;
        };
        for (map, value) in params.named() {
            // TPF2 wrote the file straight into the map: `map_albedo = { fileName = ... }`.
            if let Some(file) = value.as_table().and_then(|t| t.get("fileName")) {
                if let Some(path) = file.as_str() {
                    out.push(TextureRef {
                        map: map.to_string(),
                        sampler: String::new(),
                        path: path.to_string(),
                        span: file.span,
                    });
                }
                continue;
            }
            let Some(samplers) = value
                .as_table()
                .and_then(|t| t.get_table("fragmentSamplers"))
            else {
                continue;
            };
            for (sampler, s) in samplers.named() {
                if let Some(file) = s.as_table().and_then(|t| t.get("fileName")) {
                    if let Some(path) = file.as_str() {
                        out.push(TextureRef {
                            map: map.to_string(),
                            sampler: sampler.to_string(),
                            path: path.to_string(),
                            span: file.span,
                        });
                    }
                }
            }
        }
        out
    }

    /// Rewrite texture paths with `f`; `None` leaves a path unchanged.
    pub fn rewrite_textures(
        &self,
        mut f: impl FnMut(&TextureRef) -> Option<String>,
    ) -> Result<String, ParseError> {
        let mut edits = Edits::new();
        for t in self.textures() {
            if let Some(new) = f(&t) {
                edits.replace_string(t.span, &new);
            }
        }
        edits.apply(&self.file.src)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const BODY: &str = r#"function data()
return {
	order = 0,
	params = {
		map_albedo_opacity = {
			fragmentSamplers = {
				albedoOpacityTex = {
					fileName = "tex/body_alb.dds",
					magFilter = "LINEAR", minFilter = "LINEAR_MIPMAP_LINEAR",
					type = "TWOD", wrapS = "REPEAT", wrapT = "REPEAT",
				},
			},
		},
		map_normal = { fragmentSamplers = { normalTex = { fileName = "tex/body_nrm.dds", redGreen = true } } },
		two_sided = { fragmentProperties = { twoSided = false } },
	},
	type = "PHYSICAL_NRML_MAP",
}
end
"#;

    #[test]
    fn reads_type_and_textures() {
        let m = Mtl::parse(BODY).unwrap();
        assert_eq!(m.material_type(), Some("PHYSICAL_NRML_MAP"));
        assert!(m.is_known_type());
        let t = m.textures();
        assert_eq!(t.len(), 2);
        assert_eq!(
            (t[0].map.as_str(), t[0].sampler.as_str(), t[0].path.as_str()),
            ("map_albedo_opacity", "albedoOpacityTex", "tex/body_alb.dds")
        );
        assert_eq!(friendly_map_name(&t[1].map), "Normal (surface detail)");
    }

    #[test]
    fn reads_tpf2_style_textures() {
        let m = Mtl::parse(
            r#"function data() return { params = {
                map_albedo_opacity = { fileName = "vehicle/train/x/body_albedo.dds", type = "TWOD" },
                map_normal = { fileName = "vehicle/train/x/body_nrml.dds" },
            }, type = "PHYSICAL_NRML_MAP" } end"#,
        )
        .unwrap();
        let t = m.textures();
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].map, "map_albedo_opacity");
        assert_eq!(t[0].path, "vehicle/train/x/body_albedo.dds");
    }

    #[test]
    fn rewrites_only_the_chosen_texture() {
        let m = Mtl::parse(BODY).unwrap();
        let out = m
            .rewrite_textures(|t| {
                (t.map == "map_albedo_opacity").then(|| "tex/body_red_alb.dds".into())
            })
            .unwrap();
        assert_eq!(
            out,
            BODY.replace("tex/body_alb.dds", "tex/body_red_alb.dds")
        );
    }
}
