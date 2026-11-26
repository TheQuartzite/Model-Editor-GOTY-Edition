//! OpenRaster (.ora): a zip holding one PNG per layer and a `stack.xml`.
//! Krita, GIMP and MyPaint open these too.

use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use image::RgbaImage;
use zip::write::SimpleFileOptions;

use crate::document::{BlendMode, DocState, Layer};

use super::Loaded;

fn png_bytes(img: &RgbaImage) -> super::Result<Vec<u8>> {
    let mut buf = Vec::new();
    img.write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(buf)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn save(path: &Path, state: &DocState, labels: &[String; 4]) -> super::Result<()> {
    let err = |e: &dyn std::fmt::Display| format!("Could not save {}: {e}", path.display());
    let f = File::create(path).map_err(|e| err(&e))?;
    let mut zip = zip::ZipWriter::new(f);
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    // PNGs are already compressed, so storing them is faster and barely bigger.
    zip.start_file("mimetype", stored).map_err(|e| err(&e))?;
    zip.write_all(b"image/openraster").map_err(|e| err(&e))?;

    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<image version=\"0.0.5\" w=\"{}\" h=\"{}\" xmlns:malen=\"https://malen.org/ns\"",
        state.width, state.height
    );
    for (i, l) in labels.iter().enumerate() {
        if !l.is_empty() {
            xml.push_str(&format!(
                " malen:label-{}=\"{}\"",
                "rgba".as_bytes()[i] as char,
                xml_escape(l)
            ));
        }
    }
    xml.push_str(">\n<stack>\n");
    // OpenRaster lists the top layer first.
    for (i, layer) in state.layers.iter().enumerate().rev() {
        let src = format!("data/layer{i}.png");
        xml.push_str(&format!(
            "<layer name=\"{}\" src=\"{}\" x=\"0\" y=\"0\" opacity=\"{:.4}\" visibility=\"{}\" composite-op=\"{}\"{}/>\n",
            xml_escape(&layer.name),
            src,
            layer.opacity,
            if layer.visible { "visible" } else { "hidden" },
            layer.blend.ora_op(),
            if i == state.active { " selected=\"true\"" } else { "" },
        ));
        zip.start_file(&src, stored).map_err(|e| err(&e))?;
        zip.write_all(&png_bytes(&layer.pixels)?)
            .map_err(|e| err(&e))?;
    }
    xml.push_str("</stack>\n</image>\n");
    zip.start_file("stack.xml", SimpleFileOptions::default())
        .map_err(|e| err(&e))?;
    zip.write_all(xml.as_bytes()).map_err(|e| err(&e))?;

    let merged = state.flatten();
    let thumb = image::imageops::thumbnail(&merged, 256.min(state.width), 256.min(state.height));
    zip.start_file("Thumbnails/thumbnail.png", stored)
        .map_err(|e| err(&e))?;
    zip.write_all(&png_bytes(&thumb)?).map_err(|e| err(&e))?;
    zip.start_file("mergedimage.png", stored)
        .map_err(|e| err(&e))?;
    zip.write_all(&png_bytes(&merged)?).map_err(|e| err(&e))?;
    zip.finish().map_err(|e| err(&e))?;
    Ok(())
}

pub fn load(path: &Path) -> super::Result<Loaded> {
    let err = |e: &dyn std::fmt::Display| format!("Could not open {}: {e}", path.display());
    let f = File::open(path).map_err(|e| err(&e))?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| err(&e))?;
    let mut xml = String::new();
    zip.by_name("stack.xml")
        .map_err(|e| err(&e))?
        .read_to_string(&mut xml)
        .map_err(|e| err(&e))?;
    let doc = roxmltree::Document::parse(&xml).map_err(|e| err(&e))?;
    let root = doc.root_element();
    let w: u32 = root
        .attribute("w")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| err(&"missing width"))?;
    let h: u32 = root
        .attribute("h")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| err(&"missing height"))?;
    if w == 0 || h == 0 || w > 32768 || h > 32768 {
        return Err(err(&format!("unsupported size {w}x{h}")));
    }

    let mut labels: [String; 4] = Default::default();
    for (i, c) in ['r', 'g', 'b', 'a'].iter().enumerate() {
        if let Some(v) = root.attributes().find(|a| a.name() == format!("label-{c}")) {
            labels[i] = v.value().to_string();
        }
    }

    // Nested stacks (groups) are flattened into one list; document order is top-first.
    let mut layers = Vec::new();
    let mut active = None;
    for node in root.descendants().filter(|n| n.has_tag_name("layer")) {
        let Some(src) = node.attribute("src") else {
            continue;
        };
        let mut bytes = Vec::new();
        zip.by_name(src)
            .map_err(|e| err(&e))?
            .read_to_end(&mut bytes)
            .map_err(|e| err(&e))?;
        let img = image::load_from_memory(&bytes)
            .map_err(|e| err(&e))?
            .to_rgba8();
        let x: i64 = node
            .attribute("x")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let y: i64 = node
            .attribute("y")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut canvas = RgbaImage::new(w, h);
        image::imageops::replace(&mut canvas, &img, x, y);
        let mut layer = Layer::new(node.attribute("name").unwrap_or("Layer"), canvas);
        layer.opacity = node
            .attribute("opacity")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0f32)
            .clamp(0.0, 1.0);
        layer.visible = node.attribute("visibility") != Some("hidden");
        layer.blend = BlendMode::from_ora(node.attribute("composite-op").unwrap_or("svg:src-over"));
        if node.attribute("selected") == Some("true") {
            active = Some(layers.len());
        }
        layers.push(layer);
    }
    if layers.is_empty() {
        layers.push(Layer::blank("Background", w, h));
    }
    let n = layers.len();
    layers.reverse();
    let mut state = DocState::new(layers.remove(0));
    state.layers.extend(layers);
    state.width = w;
    state.height = h;
    state.active = active.map(|a| n - 1 - a).unwrap_or(n - 1);
    Ok(Loaded {
        state,
        channel_labels: labels,
        dds_format: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_layers() {
        let mut bg = Layer::new(
            "Back <1>",
            RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255])),
        );
        bg.blend = BlendMode::Normal;
        let mut top = Layer::new(
            "Top",
            RgbaImage::from_pixel(4, 4, image::Rgba([9, 8, 7, 100])),
        );
        top.opacity = 0.5;
        top.blend = BlendMode::Multiply;
        top.visible = false;
        let mut st = DocState::new(bg);
        st.layers.push(top);
        st.active = 0;
        let labels = ["".into(), "".into(), "".into(), "gloss".into()];
        let p = std::env::temp_dir().join(format!("malen-ora-{}.ora", std::process::id()));
        save(&p, &st, &labels).unwrap();
        let back = load(&p).unwrap();
        assert_eq!(back.state.layers.len(), 2);
        assert_eq!(back.state.layers[0].name, "Back <1>");
        assert_eq!(back.state.layers[1].blend, BlendMode::Multiply);
        assert!(!back.state.layers[1].visible);
        assert!((back.state.layers[1].opacity - 0.5).abs() < 1e-3);
        assert_eq!(*back.state.layers[1].pixels, *st.layers[1].pixels);
        assert_eq!(back.state.active, 0);
        assert_eq!(back.channel_labels[3], "gloss");
    }
}
