// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Line based editing of hand written TOML files.
//!
//! `compositor.toml` is full of comments that explain every key; a parse
//! and re-serialise round trip would drop them. These edits touch only the
//! lines of the keys they change and append new keys after the last key of
//! their table.

/// One `key = value` line.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub line: usize,
    pub key: String,
    pub value: toml::Value,
}

/// A table or an element of an array of tables: the header line (`None`
/// for the keys before the first header) and the end of its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    header: Option<usize>,
    end: usize,
}

impl Span {
    fn body(self) -> std::ops::Range<usize> {
        self.header.map_or(0, |h| h + 1)..self.end
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Header {
    Table(String),
    Array(String),
}

fn header(line: &str) -> Option<Header> {
    let t = line.trim();
    let t = match t.find('#') {
        // A `#` inside quotes is part of the name; table names here never
        // contain one, so a plain search is enough.
        Some(i) => t[..i].trim_end(),
        None => t,
    };
    if let Some(inner) = t.strip_prefix("[[").and_then(|r| r.strip_suffix("]]")) {
        return Some(Header::Array(inner.trim().trim_matches('"').to_owned()));
    }
    t.strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .map(|inner| Header::Table(inner.trim().trim_matches('"').to_owned()))
}

/// The key and value of a `key = value` line, `None` for comments, blank
/// lines, headers and dotted keys.
fn entry(line: &str) -> Option<(String, toml::Value)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with('#') || t.starts_with('[') {
        return None;
    }
    let table: toml::Table = toml::from_str(t).ok()?;
    let mut it = table.into_iter();
    let (k, v) = it.next()?;
    if it.next().is_some() || matches!(v, toml::Value::Table(_)) {
        return None;
    }
    Some((k, v))
}

/// A key as TOML spells it: bare when possible, quoted otherwise.
pub fn key_text(key: &str) -> String {
    let bare = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        key.to_owned()
    } else {
        toml::Value::String(key.to_owned()).to_string()
    }
}

/// A TOML document as editable lines.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Document {
    lines: Vec<String>,
}

impl Document {
    pub fn parse(text: &str) -> Self {
        Self {
            lines: text.lines().map(str::to_owned).collect(),
        }
    }

    pub fn to_text(&self) -> String {
        let mut s = self.lines.join("\n");
        s.push('\n');
        s
    }

    fn spans(&self) -> Vec<(Option<Header>, Span)> {
        let mut out: Vec<(Option<Header>, Span)> = Vec::new();
        let mut current: (Option<Header>, Option<usize>) = (None, None);
        for (i, line) in self.lines.iter().enumerate() {
            if let Some(h) = header(line) {
                out.push((
                    current.0.take(),
                    Span {
                        header: current.1,
                        end: i,
                    },
                ));
                current = (Some(h), Some(i));
            }
        }
        out.push((
            current.0,
            Span {
                header: current.1,
                end: self.lines.len(),
            },
        ));
        out
    }

    fn table(&self, name: &str) -> Option<Span> {
        self.spans()
            .into_iter()
            .find(|(h, _)| *h == Some(Header::Table(name.to_owned())))
            .map(|(_, s)| s)
    }

    fn entries_in(&self, span: Span) -> Vec<Entry> {
        span.body()
            .filter_map(|i| {
                let line = self.lines.get(i)?;
                entry(line).map(|(key, value)| Entry {
                    line: i,
                    key,
                    value,
                })
            })
            .collect()
    }

    /// The keys of table `[name]` in file order.
    pub fn entries(&self, table: &str) -> Vec<Entry> {
        self.table(table)
            .map(|s| self.entries_in(s))
            .unwrap_or_default()
    }

    pub fn get(&self, table: &str, key: &str) -> Option<toml::Value> {
        self.entries(table)
            .into_iter()
            .find(|e| e.key == key)
            .map(|e| e.value)
    }

    /// Where a new key of `span` goes: after its last key, or right below
    /// the header when it has none.
    fn insert_point(&self, span: Span) -> usize {
        self.entries_in(span)
            .last()
            .map_or(span.header.map_or(0, |h| h + 1), |e| e.line + 1)
    }

    fn append_header(&mut self, header: String) -> usize {
        if self.lines.last().is_some_and(|l| !l.trim().is_empty()) {
            self.lines.push(String::new());
        }
        self.lines.push(header);
        self.lines.len() - 1
    }

    /// Set the first key of `[table]` for which `matches` holds, writing it
    /// as `key`; adds the key (and the table) when there is none.
    pub fn set_where(
        &mut self,
        table: &str,
        matches: impl Fn(&str) -> bool,
        key: &str,
        value: &toml::Value,
    ) {
        let line = format!("{} = {value}", key_text(key));
        let span = match self.table(table) {
            Some(s) => s,
            None => {
                let h = self.append_header(format!("[{table}]"));
                Span {
                    header: Some(h),
                    end: h + 1,
                }
            }
        };
        if let Some(e) = self.entries_in(span).into_iter().find(|e| matches(&e.key)) {
            if let Some(l) = self.lines.get_mut(e.line) {
                *l = line;
            }
            return;
        }
        let at = self.insert_point(span);
        self.lines.insert(at, line);
    }

    pub fn set(&mut self, table: &str, key: &str, value: &toml::Value) {
        self.set_where(table, |k| k == key, key, value);
    }

    /// Remove every key of `[table]` for which `matches` holds; returns
    /// how many lines went.
    pub fn remove_where(&mut self, table: &str, matches: impl Fn(&str) -> bool) -> usize {
        let Some(span) = self.table(table) else {
            return 0;
        };
        let doomed: Vec<usize> = self
            .entries_in(span)
            .into_iter()
            .filter(|e| matches(&e.key))
            .map(|e| e.line)
            .collect();
        for &i in doomed.iter().rev() {
            self.lines.remove(i);
        }
        doomed.len()
    }

    /// The elements of `[[name]]` with their keys.
    pub fn array(&self, name: &str) -> Vec<Vec<Entry>> {
        self.spans()
            .into_iter()
            .filter(|(h, _)| *h == Some(Header::Array(name.to_owned())))
            .map(|(_, s)| self.entries_in(s))
            .collect()
    }

    /// Write `values` into the `[[name]]` element `pick` chooses by index
    /// from all elements, or into a new one at the end. `None` removes a
    /// key; lines that already say the same are left alone.
    pub fn set_in_array(
        &mut self,
        name: &str,
        pick: impl Fn(&[Vec<Entry>]) -> Option<usize>,
        values: &[(&str, Option<toml::Value>)],
    ) {
        let header_line = match pick(&self.array(name)).and_then(|i| {
            self.spans()
                .into_iter()
                .filter(|(h, _)| *h == Some(Header::Array(name.to_owned())))
                .nth(i)
                .and_then(|(_, s)| s.header)
        }) {
            Some(line) => line,
            None => self.append_header(format!("[[{name}]]")),
        };
        for (key, value) in values {
            // Lines move as keys come and go, so the span is looked up again
            // for every key; the element keeps its header line.
            let Some(span) = self
                .spans()
                .into_iter()
                .map(|(_, s)| s)
                .find(|s| s.header == Some(header_line))
            else {
                return;
            };
            let old = self.entries_in(span).into_iter().find(|e| e.key == *key);
            match (old, value) {
                (Some(e), Some(value)) if e.value == *value => {}
                (Some(e), Some(value)) => {
                    if let Some(l) = self.lines.get_mut(e.line) {
                        *l = format!("{} = {value}", key_text(key));
                    }
                }
                (Some(e), None) => {
                    self.lines.remove(e.line);
                }
                (None, Some(value)) => {
                    let at = self.insert_point(span);
                    self.lines
                        .insert(at, format!("{} = {value}", key_text(key)));
                }
                (None, None) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# Compositor
version = 1

[input]
# Layout
keyboard_layout = \"de\"
repeat_delay = 600

# Outputs
[[output]]
name = \"eDP-1\"
scale = 1.5

[keys]
# Terminal
\"Super+Return\" = \"terminal\"
\"Super+q\" = \"close\" # schliessen
";

    fn s(v: &str) -> toml::Value {
        toml::Value::String(v.to_owned())
    }

    #[test]
    fn reads_tables_arrays_and_entries() {
        let d = Document::parse(SAMPLE);
        assert_eq!(d.get("input", "keyboard_layout"), Some(s("de")));
        assert_eq!(
            d.get("input", "repeat_delay"),
            Some(toml::Value::Integer(600))
        );
        let keys: Vec<String> = d.entries("keys").into_iter().map(|e| e.key).collect();
        assert_eq!(keys, ["Super+Return", "Super+q"]);
        let outputs = d.array("output");
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0][1].value, toml::Value::Float(1.5));
        assert!(d.entries("missing").is_empty());
    }

    #[test]
    fn replacing_a_key_keeps_comments() {
        let mut d = Document::parse(SAMPLE);
        d.set("input", "repeat_delay", &toml::Value::Integer(450));
        let t = d.to_text();
        assert!(t.contains("# Layout\nkeyboard_layout = \"de\"\nrepeat_delay = 450\n"));
        assert!(t.contains("# Compositor"));
        assert_eq!(t.lines().count(), SAMPLE.lines().count());
    }

    #[test]
    fn new_keys_follow_the_last_key_of_their_table() {
        let mut d = Document::parse(SAMPLE);
        d.set("input", "tap_to_click", &toml::Value::Boolean(true));
        let t = d.to_text();
        assert!(t.contains("repeat_delay = 600\ntap_to_click = true\n\n# Outputs"));
    }

    #[test]
    fn missing_tables_are_appended() {
        let mut d = Document::parse("version = 1\n");
        d.set("keys", "Super+t", &s("terminal"));
        assert_eq!(
            d.to_text(),
            "version = 1\n\n[keys]\n\"Super+t\" = \"terminal\"\n"
        );
        let mut empty = Document::parse("");
        empty.set("input", "natural_scroll", &toml::Value::Boolean(false));
        assert_eq!(
            empty.get("input", "natural_scroll"),
            Some(toml::Value::Boolean(false))
        );
    }

    #[test]
    fn set_where_matches_other_spellings() {
        let mut d = Document::parse(SAMPLE);
        d.set_where(
            "keys",
            |k| k.eq_ignore_ascii_case("super+Q"),
            "Super+q",
            &s("none"),
        );
        let t = d.to_text();
        assert!(t.contains("\"Super+q\" = \"none\"\n"));
        assert!(!t.contains("# schliessen"));
    }

    #[test]
    fn removes_matching_keys() {
        let mut d = Document::parse(SAMPLE);
        assert_eq!(d.remove_where("keys", |k| k.starts_with("Super")), 2);
        assert!(d.entries("keys").is_empty());
        assert!(d.to_text().contains("# Terminal\n"));
        assert_eq!(d.remove_where("nothing", |_| true), 0);
    }

    #[test]
    fn array_elements_are_updated_or_added() {
        let mut d = Document::parse(SAMPLE);
        let named = |wanted: &'static str| {
            move |elements: &[Vec<Entry>]| {
                elements
                    .iter()
                    .position(|e| e.iter().any(|e| e.key == "name" && e.value == s(wanted)))
            }
        };
        d.set_in_array(
            "output",
            named("eDP-1"),
            &[
                ("scale", Some(toml::Value::Float(2.0))),
                ("x", Some(toml::Value::Integer(0))),
                ("mirror", None),
            ],
        );
        d.set_in_array(
            "output",
            named("HDMI-A-1"),
            &[
                ("name", Some(s("HDMI-A-1"))),
                ("scale", Some(toml::Value::Float(1.0))),
                ("x", Some(toml::Value::Integer(1280))),
            ],
        );
        let outputs = d.array("output");
        assert_eq!(outputs.len(), 2);
        let first: Vec<(&str, &toml::Value)> = outputs[0]
            .iter()
            .map(|e| (e.key.as_str(), &e.value))
            .collect();
        assert_eq!(
            first,
            [
                ("name", &s("eDP-1")),
                ("scale", &toml::Value::Float(2.0)),
                ("x", &toml::Value::Integer(0))
            ]
        );
        assert_eq!(outputs[1].len(), 3);
        let reparsed: toml::Table = toml::from_str(&d.to_text()).unwrap_or_else(|e| panic!("{e}"));
        assert!(reparsed.contains_key("keys"));
    }

    #[test]
    fn quotes_keys_only_when_needed() {
        assert_eq!(key_text("repeat_delay"), "repeat_delay");
        assert_eq!(key_text("Super+Return"), "\"Super+Return\"");
        assert_eq!(key_text("a\"b"), "'a\"b'");
    }
}
