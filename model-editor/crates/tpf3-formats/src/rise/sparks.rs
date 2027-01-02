//! Sparks where the head of a pantograph touches the wire: two particle emitters, a
//! bluish flash and glowing bits that fall from it. The script ([`super::script`])
//! finds them by their ids and keeps them off except in short bursts.

use std::path::{Path, PathBuf};

use crate::lua::{quote, Edits};
use crate::mdl::{Mdl, NodeInfo};
use crate::mdl_edit::{insert_entry, num, remove_entry, set_field, world_of};
use crate::mdl_tree;
use crate::particles;
use crate::parts::leaf;
use crate::scene::invert;

/// The picture of both, beside the model: a soft round dot.
const PICTURE: &str = "mat/tex/pantograph_spark_alb.dds";

fn ids(number: usize) -> [String; 2] {
    ["flash", "sparks"].map(|k| format!("pantograph{number}_{k}"))
}

/// The picture's file, if the model in `dir` hasn't got it.
pub(super) fn picture(dir: &Path) -> Option<(PathBuf, Vec<u8>)> {
    let file = dir.join(PICTURE);
    (!file.exists()).then(|| {
        let size = 32u32;
        let img = image::RgbaImage::from_fn(size, size, |x, y| {
            let [dx, dy] = [x, y].map(|v| (f64::from(v) + 0.5) / f64::from(size) * 2.0 - 1.0);
            let near = (1.0 - dx.hypot(dy)).max(0.0);
            image::Rgba([255, 255, 255, (near.powf(1.5) * 255.0).round() as u8])
        });
        (file, crate::decal::art::to_dds(&img))
    })
}

fn curve(points: &[(f64, String)]) -> String {
    let list: String = points
        .iter()
        .map(|(t, v)| {
            format!(
                "{{ time = {}, value = {v}, easing = \"Linear\", }}, ",
                num(*t)
            )
        })
        .collect();
    format!("{{ curve = {{ {list}}}, }}")
}

fn between(min: f64, max: f64) -> String {
    format!(
        "{{ randomMinMax = {{ min = {}, max = {}, }}, }}",
        num(min),
        num(max)
    )
}

/// Both emitters, on the node `child` at `at` in its space.
fn emitters(number: usize, child: &str, at: [f64; 3]) -> [String; 2] {
    let fixed = |v: f64| format!("{{ value = {}, }}", num(v));
    let plain = |v: &[(f64, f64)]| curve(&v.iter().map(|(t, v)| (*t, num(*v))).collect::<Vec<_>>());
    let text = |v: [&str; 2]| curve(&[(0.0, v[0].into()), (1.0, v[1].into())]);
    let [flash, sparks] = ids(number);
    let place = |id: &str| {
        format!(
            "particleId = {}, child = {}, position = {{ {}, }}, albedoTexture = {}, maxDistance = 400",
            quote(id),
            quote(child),
            at.map(num).join(", "),
            quote(PICTURE)
        )
    };
    [
        // It stays with the head, so the vehicle's speed isn't damped.
        format!(
            "{{ {}, frequency = {}, lifeTime = {}, velocityDampingFactor = 0, directionMovementFactor = {}, noiseFactor = {}, sizeOverLifeTime = {}, alphaOverLifeTime = {}, colorOverLifeTime = {}, emissiveScale = {}, }}",
            place(&flash),
            fixed(45.0),
            between(0.04, 0.12),
            fixed(0.0),
            fixed(0.0),
            curve(&[(0.0, between(0.3, 0.7)), (1.0, fixed(0.15))]),
            plain(&[(0.0, 1.0), (1.0, 0.0)]),
            text(["{ 0.7, 0.85, 1, }", "{ 0.45, 0.6, 1, }"]),
            plain(&[(0.0, 30.0), (1.0, 10.0)]),
        ),
        // The fall is a speed over life: that has a direction, which the docs leave open
        // for `gravity`.
        format!(
            "{{ {}, frequency = {}, lifeTime = {}, velocityDampingFactor = 1, velocityOverLifeTime = {}, directionMovementFactor = {}, noiseFactor = {}, sizeOverLifeTime = {}, alphaOverLifeTime = {}, colorOverLifeTime = {}, emissiveScale = {}, }}",
            place(&sparks),
            fixed(110.0),
            between(0.2, 0.6),
            text(["{ 0, 0, 0.5, }", "{ 0, 0, -4, }"]),
            between(0.8, 2.0),
            fixed(0.0),
            curve(&[(0.0, between(0.03, 0.06)), (1.0, fixed(0.015))]),
            plain(&[(0.0, 1.0), (0.7, 1.0), (1.0, 0.0)]),
            text(["{ 1, 0.9, 0.65, }", "{ 1, 0.45, 0.12, }"]),
            plain(&[(0.0, 20.0), (1.0, 6.0)]),
        ),
    ]
}

/// The node to hang them on, and the point `at` of the model in its space: the head of
/// pantograph `number`, or for one that wasn't split here what `top` hangs on, as the
/// wire is over the same spot whatever its arms do.
fn place(mdl: &Mdl, number: usize, top: usize, at: [f64; 3]) -> Option<(String, [f64; 3])> {
    let nodes: Vec<NodeInfo> = mdl.nodes(0);
    let head = format!("pantograph{number}_head");
    let on = nodes
        .iter()
        .position(|n| leaf(&n.node_path) == head)
        .or_else(|| nodes.get(top)?.parent)
        .unwrap_or(0);
    let back = invert(&world_of(mdl, 0, on))?;
    let p = [0, 1, 2].map(|r| {
        let v = back[r] * at[0] + back[4 + r] * at[1] + back[8 + r] * at[2] + back[12 + r];
        (v * 1000.0).round() / 1000.0
    });
    Some((leaf(&nodes.get(on)?.node_path).to_string(), p))
}

/// Give pantograph `number` its emitters where its head touches the wire, at `at` in the
/// model, in the place of any it had; or only take those away, without `at`.
pub(super) fn fit(
    mdl: &Mdl,
    number: usize,
    top: usize,
    at: Option<[f64; 3]>,
) -> Result<String, String> {
    const COMPUTED: &str =
        "the model's particle emitters are made by a script, so sparks can't be added to them";
    let src = &mdl.file.src;
    let mut e = Edits::new();
    let ids = ids(number);
    let list = mdl_tree::at(&mdl.file.root, &particles::list());
    for n in list
        .and_then(|l| l.as_table())
        .into_iter()
        .flat_map(|t| t.array())
    {
        let id = n.as_table().and_then(|t| t.get_str("particleId"));
        if id.is_some_and(|id| ids.iter().any(|i| i == id)) {
            remove_entry(&mut e, src, n.span.start, n.span.end);
        }
    }
    let bare = Mdl::parse(e.apply(src).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let Some(at) = at else {
        return Ok(bare.file.src);
    };
    let (child, at) = place(&bare, number, top, at).ok_or("its place can't be worked out")?;
    let new = emitters(number, &child, at);
    let src = &bare.file.src;
    let root = &bare.file.root;
    let mut e = Edits::new();
    if let Some(list) = mdl_tree::at(root, &particles::list()) {
        list.as_table().ok_or(COMPUTED)?;
        for t in &new {
            insert_entry(&mut e, src, list, t);
        }
    } else {
        let list = format!("{{ {}, }}", new.join(", "));
        if let Some(system) = mdl_tree::at(root, &particles::system()) {
            system.as_table().ok_or(COMPUTED)?;
            set_field(&mut e, src, system, "emitters", &list);
        } else {
            let meta = bare
                .table()
                .get("metadata")
                .ok_or("the model has no metadata")?;
            set_field(
                &mut e,
                src,
                meta,
                "particleSystem",
                &format!("{{ emitters = {list}, }}"),
            );
        }
    }
    e.apply(src).map_err(|e| e.to_string())
}
