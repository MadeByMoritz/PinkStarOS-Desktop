// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Label tags with a short text, e.g. `PY` or `MP3`, generated as an SVG
//! layer. The text uses a small built-in stroke font, so no font files are
//! needed and every size stays crisp.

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

const HEADER: &str = "<!-- SPDX-License-Identifier: LicenseRef-MOL-1.0 -->\n";

/// A label tag as a standalone SVG for the given pixel size: a glossy tag
/// with the text on the 256 unit master, a plain coloured strip on the 16
/// and 24 px grids where text would not be legible.
pub fn svg(text: &str, color: Rgba, size: u32) -> Result<String> {
    let light = hex(mix(color, Rgba::opaque(255, 255, 255), 0.45));
    let base = hex(color);
    let dark = hex(mix(color, Rgba::opaque(0, 0, 0), 0.45));
    if size <= 24 {
        let (canvas, x, y, w, h) = if size <= 16 {
            (16, 2.5, 9.5, 11.0, 4.0)
        } else {
            (24, 3.5, 14.5, 17.0, 6.0)
        };
        return Ok(format!(
            "{HEADER}<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{canvas}\" height=\"{canvas}\" viewBox=\"0 0 {canvas} {canvas}\">\
             <defs><linearGradient id=\"t\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" y1=\"{y}\" x2=\"0\" y2=\"{y2}\">\
             <stop offset=\"0\" stop-color=\"{light}\"/><stop offset=\"1\" stop-color=\"{dark}\"/></linearGradient></defs>\
             <rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"url(#t)\" stroke=\"#0B0B0F\" stroke-width=\"1\"/></svg>\n",
            y2 = y + h,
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
            let text = svg("C++", Rgba::opaque(0x3d, 0x8b, 0xeb), size).unwrap();
            Document::parse(&text, Path::new("label.svg"), None).unwrap();
        }
    }

    #[test]
    fn every_font_glyph_is_well_formed() {
        let all = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+#-./";
        let path = text_path(all, 0.0, 0.0, 1.0).unwrap();
        assert!(path.starts_with('M'));
        assert!(text_path("ä", 0.0, 0.0, 1.0).is_err());
    }
}
