//! Objects that stand for something other than a shape: the official editor's
//! `|seat_…`, `|label`, `|bounding_box` and so on, emitters, and lights.

use super::geom::{linear, placement, M3};
use super::names;
use super::read::{Light, LightKind, M4};
use crate::lua::quote;
use crate::mdl::mat_mul;
use crate::mdl_edit::num;
use crate::particles;
use crate::parts::mat_lua;

/// What a specially named object stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum Special {
    Seat {
        animation: String,
        crew: bool,
    },
    Label,
    Emitter,
    BoundingBox,
    Extent,
    Collider,
    /// Known to the official editor, but not brought over by this one.
    Unsupported,
}

/// What the object called `raw` stands for, if not simply itself.
pub fn of(raw: &str) -> Option<Special> {
    let n = names::split(raw);
    if let Some(tag) = n.tag {
        let tag = names::without_number(tag);
        if let Some(a) = tag.strip_prefix("seat_") {
            let (crew, a) = match a.strip_prefix("crew_") {
                Some(a) => (true, a),
                None => (false, a),
            };
            return Some(Special::Seat {
                animation: a.to_string(),
                crew,
            });
        }
        return Some(match tag {
            "label" => Special::Label,
            "bounding_box" => Special::BoundingBox,
            "extent" => Special::Extent,
            "collider_list" => Special::Collider,
            t if t.starts_with("draft_animal_") => Special::Unsupported,
            _ => return None,
        });
    }
    n.base
        .to_ascii_lowercase()
        .contains("emitter")
        .then_some(Special::Emitter)
}

/// The same for a node: one with "emitter" in its name is one only without a mesh.
pub fn of_node(n: &super::read::Node) -> Option<Special> {
    of(&n.name).filter(|s| *s != Special::Emitter || n.mesh.is_none())
}

/// The model's metadata, piece by piece.
#[derive(Debug, Clone, Default)]
pub struct Meta {
    pub lights: Vec<String>,
    pub seats: Vec<String>,
    pub labels: Vec<String>,
    pub emitters: Vec<String>,
}

impl Meta {
    /// `key = value` for each kind there is some of.
    pub fn blocks(&self) -> Vec<(&'static str, String)> {
        let list = |v: &[String]| {
            let v: Vec<String> = v.iter().map(|x| format!("\n\t\t\t\t{x},")).collect();
            format!("{{{}\n\t\t\t}}", v.concat())
        };
        let mut out = Vec::new();
        let mut add = |key, inner: &str, v: &[String], more: &str| {
            if !v.is_empty() {
                let l = list(v);
                out.push((key, format!("{{\n\t\t\t{inner} = {l},{more}\n\t\t}}")));
            }
        };
        add("labelList", "labels", &self.labels, "");
        add("lightSourceList", "lights", &self.lights, "");
        add(
            "particleSystem",
            "emitters",
            &self.emitters,
            "\n\t\t\tmaxDistance = 500,",
        );
        add("seatProvider", "seats", &self.seats, "");
        out
    }
}

/// A `lightSourceList` entry on the node `on`, placed at `at` in its space.
pub fn light(name: &str, on: &str, at: &M4, l: &Light) -> String {
    // The game's spots shine along their own x axis.
    let turned = super::geom::apply3(&linear(at), l.direction);
    let len = turned.iter().map(|v| v * v).sum::<f64>().sqrt();
    let x = if len > 1e-9 {
        turned.map(|v| v / len)
    } else {
        [1.0, 0.0, 0.0]
    };
    // Any two axes square to it do; y is kept level.
    let flat = (x[0] * x[0] + x[1] * x[1]).sqrt();
    let y = if flat > 1e-6 {
        [-x[1] / flat, x[0] / flat, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let z = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    let axes: M3 = std::array::from_fn(|r| [x[r], y[r], z[r]]);
    let m = placement(&axes, [at[12], at[13], at[14]]);
    let c = l.color.map(num).join(", ");
    let (kind, shape) = match l.kind {
        LightKind::Point => ("POINT", "radius = 10, ".to_string()),
        LightKind::Spot => (
            "SPOT",
            // The game counts from the middle of the cone.
            format!(
                "angleMin = {}, angleMax = {}, radius = 30, ",
                num(l.inner / 2.0),
                num(l.outer / 2.0)
            ),
        ),
        LightKind::Parallel => (
            "PARALLEL",
            "length = 10, width = 2, height = 2, ".to_string(),
        ),
    };
    format!(
        "{{ lightId = {}, meshId = {}, transf = {}, mask = 0, invertMask = true, \
         backFaceLit = false, mode = \"LIGHT\", color = {{ {c} }}, strength = {}, \
         type = \"{kind}\", {shape}fromTime = -1, toTime = -1, visibleFrom = -1, \
         visibleTo = 1600, fadeOutStart = 1400 }}",
        quote(name),
        quote(on),
        mat_lua(&m),
        num(l.strength),
    )
}

pub fn seat(on: &str, at: &M4, animation: &str, crew: bool) -> String {
    format!(
        "{{ animation = {}, crew = {crew}, group = {}, transf = {} }}",
        quote(animation),
        quote(on),
        mat_lua(at)
    )
}

/// A label from its lower left corner to `far`, the opposite corner in the space of
/// the first.
pub fn label(on: &str, at: &M4, far: &M4) -> String {
    // The corner's own scale belongs in the size.
    let (turn, rest) = super::geom::turn_and_rest(&linear(at));
    let size = super::geom::apply3(&rest, [far[12], far[13], far[14]]);
    let m = placement(&turn, [at[12], at[13], at[14]]);
    format!(
        "{{ childId = {}, type = \"LINE_NAME\", transf = {}, size = {{ {}, {} }}, \
         color = {{ 1, 1, 1 }}, fitting = \"SCALE\", alignment = \"CENTER\", \
         verticalAlignment = \"CENTER\", nLines = 1, filter = \"NONE\", renderMode = \"STD\" }}",
        quote(on),
        mat_lua(&m),
        num(size[0]),
        num(size[1]),
    )
}

/// An emitter blowing along the object's x axis, as fast as the object is long.
pub fn emitter(name: &str, on: &str, at: &M4) -> String {
    let v3 = |v: [f64; 3]| format!("{{ {}, }}", v.map(num).join(", "));
    let mut s = particles::new_emitter(on).replace(
        "position = { 0, 0, 0, }",
        &format!(
            "particleId = {}, position = {}, velocity = {{ value = {}, }}",
            quote(name),
            v3([at[12], at[13], at[14]]),
            v3([at[0], at[1], at[2]])
        ),
    );
    if name.to_ascii_lowercase().contains("smoke_dark") {
        s = s.replace("{ 0.6, 0.6, 0.6, }", "{ 0.1, 0.1, 0.1, }");
    }
    s
}

/// The box round a unit's worth of points, placed by `m`.
pub fn collider(lo: [f64; 3], hi: [f64; 3], turn: &M4) -> String {
    let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let half = [0, 1, 2].map(|k| (hi[k] - lo[k]) / 2.0);
    let mut t = crate::mdl::IDENTITY;
    t[12..15].copy_from_slice(&mid);
    format!(
        "{{\n\t\tparams = {{ halfExtents = {{ {} }} }},\n\t\ttransf = {},\n\t\ttype = \"BOX\",\n\t}}",
        half.map(num).join(", "),
        mat_lua(&mat_mul(turn, &t))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mdl::IDENTITY;

    #[test]
    fn tags_say_what_an_object_is() {
        assert_eq!(
            of("driver|seat_crew_driving_upright#1"),
            Some(Special::Seat {
                animation: "driving_upright".into(),
                crew: true
            })
        );
        assert_eq!(of("x|label.001"), Some(Special::Label));
        assert_eq!(of("emitter_smoke_dark"), Some(Special::Emitter));
        assert_eq!(of("body"), None);
        assert_eq!(of("glass|PNOL"), None);
    }

    #[test]
    fn a_light_shines_along_its_x_axis() {
        let l = Light {
            kind: LightKind::Spot,
            color: [1.0; 3],
            strength: 3.0,
            inner: 20.0,
            outer: 40.0,
            direction: [0.0, 0.0, -1.0],
        };
        let s = light("lamp", "body", &IDENTITY, &l);
        assert!(s.contains("transf = { 0, 0, -1, 0, "), "{s}");
        assert!(s.contains("angleMin = 10, angleMax = 20"), "{s}");
    }
}
