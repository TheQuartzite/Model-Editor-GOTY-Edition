//! Particle emitters: `metadata.particleSystem.emitters`. The keys, defaults and
//! shapes are from the TPF3 wiki's `.mdl` page:
//!
//! - an amount is fixed, `{ value = 30 }`, or random, `{ randomMinMax = { min = 10,
//!   max = 30 } }`;
//! - an `…OverLifeTime` key is `{ curve = { { time, value, easing }, … } }`, with
//!   `time` from 0 to 1.
//!
//! The wiki doesn't show a random amount inside a vector. Files that have one keep
//! their form; a new one is written as one amount per axis.

use crate::lua::{quote, Node, Table};
use crate::mdl::Mdl;
use crate::mdl_edit::{num, world_of};
use crate::mdl_tree::{at, keys, Step};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Amount {
    Fixed(f64),
    Random(f64, f64),
}

impl Amount {
    pub fn middle(self) -> f64 {
        match self {
            Amount::Fixed(v) => v,
            Amount::Random(a, b) => (a + b) / 2.0,
        }
    }

    fn lua(self) -> String {
        match self {
            Amount::Fixed(v) => format!("{{ value = {}, }}", num(v)),
            Amount::Random(a, b) => {
                format!(
                    "{{ randomMinMax = {{ min = {}, max = {}, }}, }}",
                    num(a),
                    num(b)
                )
            }
        }
    }
}

/// How amounts are written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Form {
    /// `30` or `{ 1, 2, 3 }`.
    Plain,
    /// `{ value = 30 }`, and for vectors one of those per axis.
    Each,
    /// `{ value = { 1, 2, 3 } }`.
    Whole,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Text,
    /// A file, for pictures.
    File,
    /// `n` numbers that can't be random.
    Plain(usize),
    /// `n` amounts, each fixed or random.
    Amounts(usize),
    /// Over the particle's life, `n` numbers per point.
    Curve(usize, Form),
}

pub struct Key {
    pub key: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub shape: Shape,
    /// What the game uses without the key.
    pub default: &'static [f64],
    pub hint: &'static str,
    /// Heading this key starts.
    pub group: Option<&'static str>,
}

const fn k(
    key: &'static str,
    label: &'static str,
    unit: &'static str,
    shape: Shape,
    default: &'static [f64],
    hint: &'static str,
) -> Key {
    Key {
        key,
        label,
        unit,
        shape,
        default,
        hint,
        group: None,
    }
}

const fn g(group: &'static str, mut key: Key) -> Key {
    key.group = Some(group);
    key
}

/// Every emitter key except `child`, in the order they're shown.
pub const KEYS: &[Key] = &[
    g("Where and how many", k("particleId", "Id", "", Shape::Text, &[], "The name the vehicle's transformator script uses to control this emitter, for example more smoke when accelerating.")),
    k("position", "Position", "m", Shape::Plain(3), &[0.0, 0.0, 0.0], "Offset from the node: forwards, left, up."),
    k("frequency", "Particles", "per second", Shape::Amounts(1), &[], "Keep it low: many particles slow the game down."),
    k("lifeTime", "Lifetime", "", Shape::Amounts(1), &[], "How long a particle lives. The wiki gives no unit; it is probably seconds."),
    g("Movement", k("velocity", "Speed", "", Shape::Amounts(3), &[0.0, 0.0, 0.0], "Along each axis: forwards, left, up.")),
    k("velocityDampingFactor", "Slowing down", "", Shape::Plain(1), &[2.5], "Damping of the movement."),
    k("gravity", "Gravity", "", Shape::Amounts(1), &[0.0], "Vertical force on the particles."),
    k("directionMovementFactor", "Random direction", "", Shape::Amounts(1), &[1.0], "How strongly particles spread in random directions."),
    k("noiseFactor", "Turbulence", "", Shape::Amounts(1), &[1.0], "How strongly noise disturbs the movement."),
    k("velocityOverLifeTime", "Speed over life", "", Shape::Curve(3, Form::Plain), &[], ""),
    g("Look", k("sizeOverLifeTime", "Size over life", "", Shape::Curve(1, Form::Each), &[], "")),
    k("alphaOverLifeTime", "Opacity over life", "0 to 1", Shape::Curve(1, Form::Plain), &[], ""),
    k("colorOverLifeTime", "Colour over life", "", Shape::Curve(3, Form::Plain), &[], ""),
    k("emissiveScale", "Glow over life", "", Shape::Curve(1, Form::Plain), &[], ""),
    g("Rotation", k("rotation", "Rotation", "", Shape::Amounts(1), &[0.0], "Fixed rotation of the picture.")),
    k("rotationByDirection", "Rotation by direction", "", Shape::Amounts(1), &[180.0], "Rotation that depends on the random direction."),
    k("rotationSpeed", "Rotation speed", "", Shape::Amounts(1), &[0.0], ""),
    g("Pictures", k("albedoTexture", "Colour texture", "", Shape::File, &[], "Empty: the game's own particle picture.")),
    k("normalMapTexture", "Normal map", "", Shape::File, &[], ""),
    k("numFrames", "Columns, rows", "", Shape::Plain(2), &[1.0, 1.0], "How many pictures the texture holds, side by side and in rows."),
    k("frame", "Picture number", "", Shape::Amounts(1), &[0.0], "Which of them to show."),
    k("frameSpeed", "Picture speed", "", Shape::Amounts(1), &[0.0], "How fast it steps through them."),
    k("frameProgressOverLifeTime", "Cycles over life", "", Shape::Amounts(1), &[0.0], "How many times it goes through all of them in a particle's life."),
];

pub const EASINGS: &[&str] = &[
    "Linear",
    "EaseOutSqrt",
    "EaseInSine",
    "EaseOutSine",
    "EaseInOutSine",
    "EaseInQuad",
    "EaseOutQuad",
    "EaseInOutQuad",
    "EaseInCubic",
    "EaseOutCubic",
    "EaseInOutCubic",
    "EaseInQuart",
    "EaseOutQuart",
    "EaseInOutQuart",
    "EaseInQuint",
    "EaseOutQuint",
    "EaseInOutQuint",
    "EaseInExpo",
    "EaseOutExpo",
    "EaseInOutExpo",
    "EaseInCirc",
    "EaseOutCirc",
    "EaseInOutCirc",
    "EaseInBack",
    "EaseOutBack",
    "EaseInOutBack",
    "EaseInElastic",
    "EaseOutElastic",
    "EaseInOutElastic",
    "EaseInBounce",
    "EaseOutBounce",
    "EaseInOutBounce",
];

/// A few seconds of light grey smoke rising from the node, as a starting point.
pub fn new_emitter(child: &str) -> String {
    format!(
        "{{ child = {}, position = {{ 0, 0, 0, }}, frequency = {{ value = 10, }}, lifeTime = {{ value = 2, }}, \
         sizeOverLifeTime = {{ curve = {{ {{ time = 0, value = {{ value = 0.2, }}, easing = \"Linear\", }}, {{ time = 1, value = {{ value = 1, }}, easing = \"Linear\", }}, }}, }}, \
         alphaOverLifeTime = {{ curve = {{ {{ time = 0, value = 0.5, easing = \"Linear\", }}, {{ time = 1, value = 0, easing = \"Linear\", }}, }}, }}, \
         colorOverLifeTime = {{ curve = {{ {{ time = 0, value = {{ 0.6, 0.6, 0.6, }}, easing = \"Linear\", }}, }}, }}, }}",
        quote(child)
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub time: f64,
    pub value: Vec<Amount>,
    pub form: Form,
    pub easing: String,
}

pub fn system() -> Vec<Step> {
    keys("metadata.particleSystem")
}

pub fn list() -> Vec<Step> {
    keys("metadata.particleSystem.emitters")
}

pub fn emitter(i: usize) -> Vec<Step> {
    [list(), vec![Step::Index(i)]].concat()
}

/// The emitters' tables. `None` if the file computes the list.
pub fn emitters(mdl: &Mdl) -> Option<Vec<&Table>> {
    let Some(n) = at(&mdl.file.root, &list()) else {
        return Some(Vec::new());
    };
    n.as_table()?.array().map(Node::as_table).collect()
}

fn numbers(t: &Table) -> Option<Vec<f64>> {
    let v: Vec<f64> = t.array().map(Node::as_number).collect::<Option<_>>()?;
    (!v.is_empty() && v.len() == t.entries.len()).then_some(v)
}

/// Read one amount or a vector of them, in any of the forms.
pub fn read_amounts(n: &Node) -> Option<(Vec<Amount>, Form)> {
    let fixed = |v: Vec<f64>| v.into_iter().map(Amount::Fixed).collect::<Vec<_>>();
    if let Some(v) = n.as_number() {
        return Some((vec![Amount::Fixed(v)], Form::Plain));
    }
    let t = n.as_table()?;
    if let Some(v) = numbers(t) {
        return Some((fixed(v), Form::Plain));
    }
    if let Some(v) = t.get("value") {
        return match v.as_number() {
            Some(v) => Some((vec![Amount::Fixed(v)], Form::Each)),
            None => Some((fixed(numbers(v.as_table()?)?), Form::Whole)),
        };
    }
    if let Some(r) = t.get_table("randomMinMax") {
        let (lo, hi) = (r.get("min")?, r.get("max")?);
        if let (Some(a), Some(b)) = (lo.as_number(), hi.as_number()) {
            return Some((vec![Amount::Random(a, b)], Form::Each));
        }
        let (a, b) = (numbers(lo.as_table()?)?, numbers(hi.as_table()?)?);
        let v = a.iter().zip(&b).map(|(a, b)| Amount::Random(*a, *b));
        return (a.len() == b.len()).then(|| (v.collect(), Form::Whole));
    }
    let v: Vec<Amount> = t
        .array()
        .map(|n| match read_amounts(n)? {
            (v, Form::Each | Form::Plain) if v.len() == 1 => Some(v[0]),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (!v.is_empty() && v.len() == t.entries.len()).then_some((v, Form::Each))
}

/// Write amounts, in `form` as far as it can hold them.
pub fn write_amounts(v: &[Amount], form: Form) -> String {
    let nums = |f: &dyn Fn(&Amount) -> f64| {
        let parts: Vec<String> = v.iter().map(|a| num(f(a))).collect();
        format!("{{ {}, }}", parts.join(", "))
    };
    let all_fixed = v.iter().all(|a| matches!(a, Amount::Fixed(_)));
    let all_random = v.iter().all(|a| matches!(a, Amount::Random(..)));
    match (form, v) {
        (Form::Plain, [Amount::Fixed(x)]) => num(*x),
        (Form::Plain, _) if all_fixed => nums(&|a| a.middle()),
        (Form::Whole, _) if all_fixed => format!("{{ value = {}, }}", nums(&|a| a.middle())),
        (Form::Whole, _) if all_random => {
            let lo = nums(&|a| match a {
                Amount::Random(a, _) | Amount::Fixed(a) => *a,
            });
            let hi = nums(&|a| match a {
                Amount::Random(_, b) | Amount::Fixed(b) => *b,
            });
            format!("{{ randomMinMax = {{ min = {lo}, max = {hi}, }}, }}")
        }
        (_, [one]) => one.lua(),
        _ => {
            let parts: Vec<String> = v.iter().map(|a| a.lua()).collect();
            format!("{{ {}, }}", parts.join(", "))
        }
    }
}

/// Read an `…OverLifeTime` value. `None` if it isn't a plain curve.
pub fn read_curve(n: &Node) -> Option<Vec<Point>> {
    let t = n.as_table()?;
    let list = match t.get("curve") {
        Some(c) => c.as_table()?,
        None => t,
    };
    list.array()
        .map(|p| {
            let p = p.as_table()?;
            let (value, form) = read_amounts(p.get("value")?)?;
            Some(Point {
                time: p.get_number("time")?,
                value,
                form,
                easing: match p.get("easing") {
                    Some(e) => e.as_str()?.to_string(),
                    None => String::new(),
                },
            })
        })
        .collect()
}

pub fn write_curve(points: &[Point]) -> String {
    let mut s = String::from("{ curve = {");
    for p in points {
        s.push_str(&format!(
            " {{ time = {}, value = {},",
            num(p.time),
            write_amounts(&p.value, p.form)
        ));
        if !p.easing.is_empty() {
            s.push_str(&format!(" easing = {},", quote(&p.easing)));
        }
        s.push_str(" },");
    }
    s.push_str(" }, }");
    s
}

/// Where an emitter sits on the model and which way its particles start (LOD 0).
pub fn place(mdl: &Mdl, e: &Table) -> ([f32; 3], [f32; 3]) {
    let three = |key: &str| -> [f64; 3] {
        e.get(key)
            .and_then(read_amounts)
            .filter(|(v, _)| v.len() == 3)
            .map_or([0.0; 3], |(v, _)| [0, 1, 2].map(|i| v[i].middle()))
    };
    let w = e
        .get_str("child")
        .and_then(|c| {
            let nodes = mdl.nodes(0);
            let i = nodes
                .iter()
                .position(|n| n.node_path.rsplit('/').next() == Some(c))?;
            Some(world_of(mdl, 0, i))
        })
        .unwrap_or(crate::mdl::IDENTITY);
    let turn = |v: [f64; 3]| [0, 1, 2].map(|r| w[r] * v[0] + w[4 + r] * v[1] + w[8 + r] * v[2]);
    let (p, v) = (turn(three("position")), turn(three("velocity")));
    (
        [0, 1, 2].map(|r| (p[r] + w[12 + r]) as f32),
        v.map(|x| x as f32),
    )
}

/// An emitter's Lua text to put in another model: its texture paths rewritten so
/// they still find their files.
pub fn portable(src: &str, e: &Node, from: &crate::path::Resolved) -> String {
    let start = e.span.start;
    let mut text = src[start..e.span.end].to_string();
    let mut found: Vec<_> = ["albedoTexture", "normalMapTexture"]
        .iter()
        .filter_map(|k| e.as_table()?.get(k))
        .collect();
    found.sort_by_key(|n| std::cmp::Reverse(n.span.start));
    for n in found {
        let new = n
            .as_str()
            .filter(|s| !s.is_empty())
            .and_then(|s| crate::path::rebase_for_copy(s, &from.content_path, &from.scope).ok());
        if let Some(new) = new {
            text.replace_range(n.span.start - start..n.span.end - start, &quote(&new));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mdl_tree::{push_item, set_at};
    use crate::path::{Resolved, Scope};

    fn node(v: &str) -> Node {
        let f = crate::lua::LuaFile::parse(format!("return {{ v = {v} }}")).unwrap();
        f.table().get("v").unwrap().clone()
    }

    #[test]
    fn amounts_keep_their_form() {
        for v in [
            "30",
            "{ 1, 2, 3, }",
            "{ value = 30, }",
            "{ value = { 1, 2, 3, }, }",
            "{ randomMinMax = { min = 10, max = 30, }, }",
            "{ randomMinMax = { min = { 0, 0, 1, }, max = { 0, 0, 2, }, }, }",
            "{ { value = 0, }, { value = 0, }, { randomMinMax = { min = 1, max = 2, }, }, }",
        ] {
            let (a, f) = read_amounts(&node(v)).unwrap_or_else(|| panic!("{v}"));
            assert_eq!(write_amounts(&a, f), v);
        }
        assert!(read_amounts(&node("{ x = 1 }")).is_none());
        assert_eq!(
            write_amounts(&[Amount::Random(1.0, 2.0)], Form::Plain),
            "{ randomMinMax = { min = 1, max = 2, }, }"
        );
    }

    #[test]
    fn curves() {
        let v = "{ curve = { { time = 0, value = { value = 1, }, easing = \"Linear\", }, { time = 1, value = { 1, 0, 0.5, }, }, }, }";
        assert_eq!(write_curve(&read_curve(&node(v)).unwrap()), v);
    }

    #[test]
    fn adds_places_and_carries_emitters() {
        let src = r#"function data() return {
	lods = { { node = { name = "RootNode", children = { { name = "stack", transf = { 0,1,0,0, -1,0,0,0, 0,0,1,0, 5,0,3,1 } } } } } },
	metadata = { },
} end"#;
        let s = push_item(src, &list(), &new_emitter("stack")).unwrap();
        let s = set_at(
            &s,
            &[emitter(0), keys("position")].concat(),
            Some("{ 1, 0, 0.5, }"),
        )
        .unwrap();
        let s = set_at(
            &s,
            &[emitter(0), keys("albedoTexture")].concat(),
            Some("\"tex/smoke.dds\""),
        )
        .unwrap();
        let m = Mdl::parse(s.as_str()).unwrap();
        let e = emitters(&m).unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(place(&m, e[0]).0, [5.0, 1.0, 3.5]);
        for key in KEYS {
            let Some(n) = e[0].get(key.key) else { continue };
            match key.shape {
                Shape::Curve(n_, _) => {
                    let c = read_curve(n).unwrap();
                    assert!(c.iter().all(|p| p.value.len() == n_), "{}", key.key);
                }
                Shape::Plain(n_) | Shape::Amounts(n_) => {
                    assert_eq!(read_amounts(n).unwrap().0.len(), n_);
                }
                _ => assert!(n.as_str().is_some()),
            }
        }
        let from = Resolved {
            scope: Scope::BaseGame,
            content_path: "vehicle/train/x/x.mdl".into(),
        };
        let t = portable(&s, at(&m.file.root, &emitter(0)).unwrap(), &from);
        assert!(t.contains("\"::/vehicle/train/x/tex/smoke.dds\""), "{t}");
    }
}
