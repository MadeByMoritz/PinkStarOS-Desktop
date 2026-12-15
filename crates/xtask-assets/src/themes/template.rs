// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A tiny template language for the theme sources.
//!
//! `{{name}}` inserts a token, `{{name/40}}` a colour token at 40 % of its
//! opacity and `{{> file}}` the rendered contents of another template from
//! the same directory. Unknown names are errors, so a typo never ends up
//! as broken CSS.

use std::collections::BTreeMap;
use std::path::Path;

use pinkstar_kit::theme::Rgba;

use crate::{Context, Error, Result};

/// A value a template can insert.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Color(Rgba),
    Text(String),
}

pub type Tokens = BTreeMap<String, Value>;

/// `#rrggbb` for opaque colours, `rgba()` otherwise.
pub fn css_color(c: Rgba) -> String {
    if c.a == 255 {
        format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
    } else {
        format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, alpha(c.a))
    }
}

/// Alpha as a short decimal, `0.5` instead of `0.502`.
pub fn alpha(a: u8) -> String {
    let v = (f32::from(a) / 255.0 * 100.0).round() / 100.0;
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() {
        "0".to_owned()
    } else {
        s.to_owned()
    }
}

/// Renders `source`; `dir` is where `{{> file}}` looks, `origin` names the
/// template in errors.
pub fn render(source: &str, tokens: &Tokens, dir: &Path, origin: &str) -> Result<String> {
    render_depth(source, tokens, dir, origin, 0)
}

fn render_depth(
    source: &str,
    tokens: &Tokens,
    dir: &Path,
    origin: &str,
    depth: usize,
) -> Result<String> {
    if depth > 4 {
        return Err(Error::new(format!("{origin}: includes nest too deep")));
    }
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find("}}").ok_or_else(|| {
            let line = line_of(source, source.len() - rest.len() + start);
            Error::new(format!("{origin}:{line}: unclosed `{{{{`"))
        })?;
        let expr = after[..end].trim();
        let line = line_of(source, source.len() - rest.len() + start);
        if let Some(file) = expr.strip_prefix('>') {
            let path = dir.join(file.trim());
            let text = std::fs::read_to_string(&path)
                .context(|| format!("{origin}:{line}: cannot read {}", path.display()))?;
            out.push_str(&render_depth(&text, tokens, dir, file.trim(), depth + 1)?);
        } else {
            out.push_str(
                &expand(expr, tokens).map_err(|e| Error::new(format!("{origin}:{line}: {e}")))?,
            );
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

fn expand(expr: &str, tokens: &Tokens) -> std::result::Result<String, String> {
    let (name, percent) = match expr.split_once('/') {
        Some((name, p)) => {
            let p: u32 = p
                .trim()
                .parse()
                .ok()
                .filter(|p| *p <= 100)
                .ok_or_else(|| format!("`{expr}`: opacity must be 0 to 100"))?;
            (name.trim(), Some(p))
        }
        None => (expr, None),
    };
    let value = tokens
        .get(name)
        .ok_or_else(|| format!("unknown token `{name}`"))?;
    match (value, percent) {
        (Value::Color(c), None) => Ok(css_color(*c)),
        (Value::Color(c), Some(p)) => {
            let a = (f32::from(c.a) * p as f32 / 100.0).round() as u8;
            Ok(css_color(c.with_alpha(a)))
        }
        (Value::Text(t), None) => Ok(t.clone()),
        (Value::Text(_), Some(_)) => Err(format!("`{name}` is no colour, `/` does not apply")),
    }
}

fn line_of(source: &str, byte: usize) -> usize {
    source[..byte.min(source.len())].matches('\n').count() + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens() -> Tokens {
        let mut t = Tokens::new();
        t.insert("pink".into(), Value::Color(Rgba::rgb(0xFF, 0x3D, 0x81)));
        t.insert("radius".into(), Value::Text("4px".into()));
        t
    }

    #[test]
    fn expands_tokens_and_opacity() {
        let dir = Path::new(".");
        let out = render(
            "a { color: {{pink}}; b: {{ pink/50 }}; r: {{radius}} }",
            &tokens(),
            dir,
            "t",
        );
        assert_eq!(
            out.ok().as_deref(),
            Some("a { color: #ff3d81; b: rgba(255, 61, 129, 0.5); r: 4px }")
        );
    }

    #[test]
    fn reports_errors_with_lines() {
        let dir = Path::new(".");
        let err = |s: &str| render(s, &tokens(), dir, "t").err().map(|e| e.to_string());
        assert_eq!(
            err("x\n{{nope}}").as_deref(),
            Some("t:2: unknown token `nope`")
        );
        assert_eq!(
            err("{{pink/200}}").as_deref(),
            Some("t:1: `pink/200`: opacity must be 0 to 100")
        );
        assert!(err("{{radius/5}}").is_some());
        assert!(err("{{pink").is_some());
        assert!(err("{{> missing.css}}").is_some());
    }

    #[test]
    fn includes_partials() {
        let dir = std::env::temp_dir().join(format!("pinkstar-template-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("part.in"), "c={{pink}}");
        let out = render("[{{> part.in}}]", &tokens(), &dir, "t");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(out.ok().as_deref(), Some("[c=#ff3d81]"));
    }

    #[test]
    fn alpha_is_short() {
        assert_eq!(alpha(255), "1");
        assert_eq!(alpha(128), "0.5");
        assert_eq!(alpha(0), "0");
        assert_eq!(alpha(200), "0.78");
    }
}
