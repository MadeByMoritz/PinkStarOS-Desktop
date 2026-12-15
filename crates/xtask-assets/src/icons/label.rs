// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Label tags with a short text, e.g. `PY` or `MP3`, generated as an SVG
//! layer. The text uses a small built-in stroke font, so no font files are
//! needed and every size stays crisp.

use super::manifest::Kind;
use crate::raster::Rgba;
use crate::{Error, Result};

/// Glyph strokes on a 4 x 6 grid, y pointing down; `;` separates strokes.
fn glyph(c: char) -> Option<&'static str> {
    Some(match c {
        'A' => "0,6 0,2 2,0 4,2 4,6;0,3.6 4,3.6",
        'B' => "0,0 0,6 3,6 4,5 4,4 3,3 0,3;0,0 3,0 4,1 4,2 3,3",
        'C' => "4,1 3,0 1,0 0,1 0,5 1,6 3,6 4,5",
        'D' => "0,0 0,6 3,6 4,5 4,1 3,0 0,0",
        'E' => "4,0 0,0 0,6 4,6;0,3 3,3",
        'F' => "4,0 0,0 0,6;0,3 3,3",
        'G' => "4,1 3,0 1,0 0,1 0,5 1,6 3,6 4,5 4,3 2,3",
        'H' => "0,0 0,6;4,0 4,6;0,3 4,3",
        'I' => "1,0 3,0;2,0 2,6;1,6 3,6",
        'J' => "4,0 4,5 3,6 1,6 0,5",
        'K' => "0,0 0,6;4,0 0,4;1.5,2.8 4,6",
        'L' => "0,0 0,6 4,6",
        'M' => "0,6 0,0 2,3 4,0 4,6",
        'N' => "0,6 0,0 4,6 4,0",
        'O' | '0' => "1,0 3,0 4,1 4,5 3,6 1,6 0,5 0,1 1,0",
        'P' => "0,6 0,0 3,0 4,1 4,2 3,3 0,3",
        'Q' => "1,0 3,0 4,1 4,5 3,6 1,6 0,5 0,1 1,0;2.5,4.5 4,6",
        'R' => "0,6 0,0 3,0 4,1 4,2 3,3 0,3;2,3 4,6",
        'S' => "4,1 3,0 1,0 0,1 0,2 1,3 3,3 4,4 4,5 3,6 1,6 0,5",
        'T' => "0,0 4,0;2,0 2,6",
        'U' => "0,0 0,5 1,6 3,6 4,5 4,0",
        'V' => "0,0 2,6 4,0",
        'W' => "0,0 1,6 2,3 3,6 4,0",
        'X' => "0,0 4,6;4,0 0,6",
        'Y' => "0,0 2,3 4,0;2,3 2,6",
        'Z' => "0,0 4,0 0,6 4,6",
        '1' => "1,1 2,0 2,6;1,6 3,6",
        '2' => "0,1 1,0 3,0 4,1 4,2 0,6 4,6",
        '3' => "0,1 1,0 3,0 4,1 4,2 3,3 1,3;3,3 4,4 4,5 3,6 1,6 0,5",
        '4' => "3,6 3,0 0,4 4,4",
        '5' => "4,0 0,0 0,3 3,3 4,4 4,5 3,6 0,6",
        '6' => "4,1 3,0 1,0 0,1 0,5 1,6 3,6 4,5 4,4 3,3 0,3",
        '7' => "0,0 4,0 1,6",
        '8' => "1,3 0,2 0,1 1,0 3,0 4,1 4,2 3,3 1,3 0,4 0,5 1,6 3,6 4,5 4,4 3,3",
        '9' => "0,5 1,6 3,6 4,5 4,1 3,0 1,0 0,1 0,2 1,3 4,3",
        '+' => "2,1.5 2,4.5;0.5,3 3.5,3",
        '#' => "1,0.5 1,5.5;3,0.5 3,5.5;0,2 4,2;0,4 4,4",
        '-' => "0.5,3 3.5,3",
        '.' => "2,5.4 2,6",
        '/' => "4,0 0,6",
        _ => return None,
    })
}

/// Grid units from one character to the next.
const ADVANCE: f32 = 6.0;

/// SVG path data for `text`, scaled by `scale`, with the top left corner of
/// the first glyph at `x`,`y`.
fn text_path(text: &str, x: f32, y: f32, scale: f32) -> Result<String> {
    let mut data = String::new();
    for (index, c) in text.chars().enumerate() {
        let strokes = glyph(c.to_ascii_uppercase())
            .ok_or_else(|| Error::new(format!("label character `{c}` is not in the font")))?;
        let origin = x + index as f32 * ADVANCE * scale;
        for stroke in strokes.split(';') {
            for (i, point) in stroke.split_whitespace().enumerate() {
                let (px, py) = point
                    .split_once(',')
                    .ok_or_else(|| Error::new("malformed glyph"))?;
                let px: f32 = px.parse().map_err(|_| Error::new("malformed glyph"))?;
                let py: f32 = py.parse().map_err(|_| Error::new("malformed glyph"))?;
                let command = if i == 0 { 'M' } else { 'L' };
                data.push_str(&format!(
                    "{command}{:.2},{:.2} ",
                    origin + px * scale,
                    y + py * scale
                ));
            }
        }
    }
    Ok(data.trim_end().to_string())
}

fn hex(color: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", color.red, color.green, color.blue)
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let channel = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Rgba::opaque(
        channel(a.red, b.red),
        channel(a.green, b.green),
        channel(a.blue, b.blue),
    )
}

/// A 3 x 5 pixel glyph, one row per entry, bit 2 is the left column.
fn pixel_glyph(c: char) -> Option<[u8; 5]> {
    Some(match c {
        'A' => [2, 5, 7, 5, 5],
        'B' => [6, 5, 6, 5, 6],
        'C' => [3, 4, 4, 4, 3],
        'D' => [6, 5, 5, 5, 6],
        'E' => [7, 4, 6, 4, 7],
        'F' => [7, 4, 6, 4, 4],
        'G' => [3, 4, 5, 5, 3],
        'H' => [5, 5, 7, 5, 5],
        'I' => [7, 2, 2, 2, 7],
        'J' => [1, 1, 1, 5, 2],
        'K' => [5, 5, 6, 5, 5],
        'L' => [4, 4, 4, 4, 7],
        'M' => [5, 7, 7, 5, 5],
        'N' => [6, 5, 5, 5, 5],
        'O' => [2, 5, 5, 5, 2],
        'P' => [6, 5, 6, 4, 4],
        'Q' => [2, 5, 5, 6, 3],
        'R' => [6, 5, 6, 5, 5],
        'S' => [3, 4, 2, 1, 6],
        'T' => [7, 2, 2, 2, 2],
        'U' => [5, 5, 5, 5, 7],
        'V' => [5, 5, 5, 5, 2],
        'W' => [5, 5, 7, 7, 5],
        'X' => [5, 5, 2, 5, 5],
        'Y' => [5, 5, 2, 2, 2],
        'Z' => [7, 1, 2, 4, 7],
        '0' => [7, 5, 5, 5, 7],
        '1' => [2, 6, 2, 2, 7],
        '2' => [6, 1, 2, 4, 7],
        '3' => [6, 1, 2, 1, 6],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 6, 1, 6],
        '6' => [3, 4, 7, 5, 7],
        '7' => [7, 1, 2, 2, 2],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 6],
        '+' => [0, 2, 7, 2, 0],
        '#' => [5, 7, 5, 7, 5],
        '-' => [0, 0, 7, 0, 0],
        '.' => [0, 0, 0, 0, 2],
        '/' => [1, 1, 2, 4, 4],
        _ => return None,
    })
}

/// A white symbol for the file family inside the 16 px corner badge.
fn kind_symbol(kind: Kind) -> &'static str {
    match kind {
        Kind::Code => "M11,10 h1 v1 h-1 Z M10,11 h1 v1 h-1 Z M11,12 h1 v1 h-1 Z M13,10 h1 v1 h-1 Z M14,11 h-1 v1 h1 Z M13,12 h1 v1 h-1 Z",
        Kind::Audio => "M12,10 h2 v1 h-1 v3 h-3 v-2 h2 Z",
        Kind::Video => "M11,10 h1 v1 h1 v1 h1 v1 h-1 v1 h-1 v1 h-1 Z",
        Kind::Archive => "M10,10 h5 v1 h-5 Z M10,12 h5 v3 h-5 Z M12,11 h1 v2 h-1 Z",
        Kind::Document => "M10,10 h5 v1 h-5 Z M10,12 h5 v1 h-5 Z M10,14 h3 v1 h-3 Z",
        Kind::Plain => "",
    }
}

const HEADER: &str = "<!-- SPDX-License-Identifier: LicenseRef-MOL-1.0 -->\n";

/// A label tag as a standalone SVG for the given pixel size: a glossy tag
/// with the text on the 256 unit master, the first two characters in a
/// 3 x 5 pixel font on a strip at 24 px, and a coloured corner with a
/// symbol for the file family at 16 px.
pub fn svg(text: &str, short: Option<&str>, color: Rgba, kind: Kind, size: u32) -> Result<String> {
    let light = hex(mix(color, Rgba::opaque(255, 255, 255), 0.45));
    let base = hex(color);
    let dark = hex(mix(color, Rgba::opaque(0, 0, 0), 0.45));
    if size <= 16 && kind == Kind::Plain {
        return Ok(format!(
            "{HEADER}<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\"/>\n"
        ));
    }
    if size <= 16 {
        return Ok(format!(
            "{HEADER}<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\">\
             <defs><linearGradient id=\"t\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" y1=\"9\" x2=\"0\" y2=\"16\">\
             <stop offset=\"0\" stop-color=\"{light}\"/><stop offset=\"1\" stop-color=\"{dark}\"/></linearGradient></defs>\
             <rect x=\"8.5\" y=\"8.5\" width=\"7\" height=\"7\" rx=\"1\" fill=\"url(#t)\" stroke=\"#0B0B0F\" stroke-width=\"1\"/>\
             <path d=\"{symbol}\" fill=\"#FFFFFF\"/></svg>\n",
            symbol = kind_symbol(kind),
        ));
    }
    if size <= 24 {
        let shown: String = short.unwrap_or(text).chars().take(2).collect();
        let n = shown.chars().count() as i32;
        let mut x = 12 - (4 * n - 1) / 2;
        let mut pixels = String::new();
        for c in shown.chars() {
            let rows = pixel_glyph(c.to_ascii_uppercase())
                .ok_or_else(|| Error::new(format!("label character `{c}` is not in the font")))?;
            for (row, bits) in rows.iter().enumerate() {
                for col in 0..3 {
                    if bits & (0b100 >> col) != 0 {
                        pixels.push_str(&format!("M{},{} h1 v1 h-1 Z ", x + col, 15 + row as i32));
                    }
                }
            }
            x += 4;
        }
        return Ok(format!(
            "{HEADER}<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\">\
             <defs><linearGradient id=\"t\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" y1=\"14\" x2=\"0\" y2=\"21\">\
             <stop offset=\"0\" stop-color=\"{light}\"/><stop offset=\"1\" stop-color=\"{dark}\"/></linearGradient></defs>\
             <rect x=\"3.5\" y=\"14.5\" width=\"17\" height=\"6\" fill=\"url(#t)\" stroke=\"#0B0B0F\" stroke-width=\"1\"/>\
             <path d=\"{pixels}\" fill=\"#FFFFFF\"/></svg>\n"
        ));
    }

    let (x, y, w, h): (f32, f32, f32, f32) = (30.0, 150.0, 196.0, 62.0);
    let n = text.chars().count().max(1) as f32;
    let scale = (h * 0.56 / 6.0).min(w * 0.8 / (ADVANCE * n - 2.0));
    let text_w = (ADVANCE * n - 2.0) * scale;
    let tx = x + (w - text_w) / 2.0;
    let ty = y + (h - 6.0 * scale) / 2.0;
    let path = text_path(text, tx, ty, scale)?;
    let stroke = 1.15 * scale;
    Ok(format!(
        "{HEADER}<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"256\" height=\"256\" viewBox=\"0 0 256 256\">\
         <defs><filter id=\"ds\" x=\"-20%\" y=\"-20%\" width=\"140%\" height=\"140%\"><feGaussianBlur stdDeviation=\"3\"/></filter>\
         <linearGradient id=\"t\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" y1=\"{y}\" x2=\"0\" y2=\"{yb}\">\
         <stop offset=\"0\" stop-color=\"{light}\"/><stop offset=\"0.5\" stop-color=\"{base}\"/><stop offset=\"1\" stop-color=\"{dark}\"/></linearGradient>\
         <linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" y1=\"{y}\" x2=\"0\" y2=\"{ym}\">\
         <stop offset=\"0\" stop-color=\"#FFFFFF\" stop-opacity=\"0.6\"/><stop offset=\"1\" stop-color=\"#FFFFFF\" stop-opacity=\"0.05\"/></linearGradient></defs>\
         <rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"8\" transform=\"translate(3 6)\" fill=\"#000000\" fill-opacity=\"0.4\" filter=\"url(#ds)\"/>\
         <rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"8\" fill=\"url(#t)\" stroke=\"#0B0B0F\" stroke-width=\"2\"/>\
         <path d=\"M{gx},{gy} h{gw} v{gh} c-{q},6 -{q2},6 -{gw},0 Z\" fill=\"url(#g)\"/>\
         <path d=\"{path}\" transform=\"translate(0 3)\" fill=\"none\" stroke=\"{dark}\" stroke-width=\"{stroke}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\
         <path d=\"{path}\" fill=\"none\" stroke=\"#FFFFFF\" stroke-width=\"{stroke}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>\n",
        yb = y + h,
        ym = y + h / 2.0,
        gx = x + 3.0,
        gy = y + 3.0,
        gw = w - 6.0,
        gh = h * 0.38,
        q = (w - 6.0) * 0.35,
        q2 = (w - 6.0) * 0.65,
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::svg::Document;
    use std::path::Path;

    #[test]
    fn labels_parse_at_all_sizes() {
        for size in [16, 24, 256] {
            let text = svg(
                "C++",
                None,
                Rgba::opaque(0x3d, 0x8b, 0xeb),
                Kind::Code,
                size,
            )
            .unwrap();
            Document::parse(&text, Path::new("label.svg"), None).unwrap();
        }
    }

    #[test]
    fn every_font_glyph_is_well_formed() {
        let all = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+#-./";
        let path = text_path(all, 0.0, 0.0, 1.0).unwrap();
        assert!(path.starts_with('M'));
        assert!(text_path("ä", 0.0, 0.0, 1.0).is_err());
        for c in all.chars() {
            assert!(pixel_glyph(c).is_some(), "{c}");
        }
    }
}
