// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Debian keyboard defaults and per-key XKB overrides.
use crate::Keyboard;
use xkbcommon::xkb;

pub fn symbol_name(sym: u32) -> Option<String> {
    let name = xkb::keysym_get_name(xkb::Keysym::new(sym));
    (!name.is_empty() && !name.starts_with("0x") && name != "NoSymbol").then_some(name)
}
/// Enumerate the named X11, vendor, multimedia and evdev keysyms once.
/// A typed XKB symbol can additionally address Unicode and newer names.
pub fn key_targets() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names = vec![
            String::new(),
            "NoSymbol".into(),
            "Prior".into(),
            "Next".into(),
            "ISO_Level3_Shift".into(),
            "F13".into(),
        ];
        let mut seen: std::collections::BTreeSet<_> = names.iter().cloned().collect();
        let mut rest = Vec::new();
        for range in [
            1..=0xffff,
            0x10081000..=0x100813ff,
            0x1008fe00..=0x1008ffff,
            0x1000ff00..=0x1000ffff,
            0x1004ff00..=0x1004ffff,
            0x1005ff00..=0x1005ffff,
            0x10000000..=0x100000ff,
            0x1000fe00..=0x1000feff,
            0x00ffffff..=0x00ffffff,
        ] {
            for raw in range {
                if let Some(name) =
                    symbol_name(raw).filter(|n| valid_target(n) && seen.insert(n.clone()))
                {
                    rest.push(name);
                }
            }
        }
        rest.sort_by_cached_key(|n| n.to_ascii_lowercase());
        names.extend(rest);
        names
    })
}
pub fn valid_target(name: &str) -> bool {
    name == "NoSymbol"
        || (!name.is_empty()
            && name.len() < 128
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            && xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS).raw() != 0)
}
impl Keyboard {
    pub fn disabled(&self, code: u32) -> bool {
        !self.remap.is_empty()
            && self
                .remap
                .get(&code.to_string())
                .is_some_and(|s| s == "NoSymbol")
    }
    pub fn from_debian(text: &str) -> Self {
        let mut k = Self::default();
        for line in text.lines() {
            let Some((name, value)) = line.split('#').next().and_then(|s| s.split_once('=')) else {
                continue;
            };
            let v = value.trim().trim_matches(['"', '\'']);
            if v.is_empty()
                || !v
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-,:+.".contains(&c))
            {
                continue;
            }
            match name.trim() {
                "XKBMODEL" => k.model = v.into(),
                "XKBLAYOUT" => k.layouts = v.split(',').map(String::from).collect(),
                "XKBVARIANT" => k.variants = v.split(',').map(String::from).collect(),
                "XKBOPTIONS" => k.options = v.into(),
                _ => {}
            }
        }
        k
    }
    pub fn compiled(&self) -> Option<xkb::Keymap> {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let map = xkb::Keymap::new_from_names(
            &ctx,
            "",
            &self.model,
            &self.xkb_layout(),
            &self.xkb_variant(),
            Some(self.options.clone()),
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )?;
        if self.remap.is_empty() {
            return Some(map);
        }
        let mut text = map.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        let start = text.find("xkb_symbols")?;
        let end = start + text[start..].find("\n};")?;
        let mut extra = String::new();
        let mut codes = String::new();
        for (code, target) in &self.remap {
            let Some(raw) = code.parse::<u32>().ok().filter(|n| *n <= 767) else {
                continue;
            };
            if !valid_target(target) || *code != raw.to_string() {
                continue;
            }
            let key = raw + 8;
            let name = if let Some(name) = map.key_get_name(key.into()) {
                name.to_owned()
            } else {
                let name = format!("O{raw:03}");
                codes.push_str(&format!("\n<{name}> = {key};"));
                name
            };
            extra.push_str(&format!("\nreplace key <{name}> {{ [ {target} ] }};"));
        }
        text.insert_str(end, &extra);
        if !codes.is_empty() {
            let start = text.find("xkb_keycodes")?;
            let end = start + text[start..].find("\n};")?;
            text.insert_str(end, &codes);
        }
        xkb::Keymap::new_from_string(
            &ctx,
            text,
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
    }

    pub fn custom_map(&self) -> Option<String> {
        if self.remap.is_empty() {
            return None;
        }
        Some(self.compiled()?.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1))
    }

    pub fn keycaps(&self, group: u32) -> std::collections::BTreeMap<u32, String> {
        let Some(map) = self.compiled() else {
            return Default::default();
        };
        (1..=125)
            .filter_map(|code| {
                if self.disabled(code) {
                    return Some((code, "×".into()));
                }
                let id = (code + 8).into();
                let sym = map
                    .key_get_syms_by_level(id, group, 0)
                    .first()
                    .or_else(|| map.key_get_syms_by_level(id, 0, 0).first())
                    .copied();
                let text = sym.map(xkb::keysym_to_utf8).unwrap_or_default();
                let text = text.trim_matches('\0');
                let name = sym.map(xkb::keysym_get_name).unwrap_or_default();
                let label = if !text.is_empty()
                    && !text.chars().any(|c| c.is_control() || c.is_whitespace())
                {
                    text
                } else {
                    match name.as_str() {
                        "BackSpace" => "⌫",
                        "Return" => "↵",
                        "Tab" => "⇥",
                        "Shift_L" | "Shift_R" => "⇧",
                        "Caps_Lock" => "⇪",
                        "space" => "␣",
                        "ISO_Level3_Shift" => "AltGr",
                        "Left" => "←",
                        "Right" => "→",
                        "Down" => "↓",
                        "Up" => "↑",
                        "Super_L" => "◆",
                        "Control_L" | "Control_R" => "Ctrl",
                        "Alt_L" | "Alt_R" => "Alt",
                        "Muhenkan" => "無変換",
                        "Henkan_Mode" => "変換",
                        "Hiragana_Katakana" => "かな",
                        "Zenkaku_Hankaku" => "半角",
                        _ if name.len() <= 5 && !name.is_empty() => &name,
                        _ => map.key_get_name(id)?,
                    }
                };
                Some((code, label.replace('&', "&&")))
            })
            .collect()
    }
    pub fn key_names(&self) -> Vec<(u32, String)> {
        let Some(map) = self.compiled() else {
            return Vec::new();
        };
        (1..=767)
            .map(|code| {
                let id = (code + 8).into();
                let Some(name) = map.key_get_name(id) else {
                    return (code, format!("{code} · evdev"));
                };
                let symbols = (0..map.num_layouts())
                    .filter_map(|group| {
                        map.key_get_syms_by_level(id, group, 0)
                            .first()
                            .copied()
                            .map(xkb::keysym_get_name)
                    })
                    .collect::<Vec<_>>()
                    .join(" / ");
                (code, format!("{code} · {name}  {symbols}"))
            })
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_targets_and_jis_disable() {
        let targets = key_targets();
        assert!(targets.len() > 1500);
        for n in [
            "Prior",
            "Next",
            "ISO_Level3_Shift",
            "F13",
            "XF86AudioMute",
            "Zenkaku_Hankaku",
            "KP_Enter",
        ] {
            assert!(targets.iter().any(|t| t == n), "{n}");
        }
        assert!(!valid_target("x] };"));
        let mut k = Keyboard::from_debian("XKBLAYOUT=jp");
        k.remap.insert("41".into(), "NoSymbol".into());
        k.remap.insert("767".into(), "Next".into());
        k.remap.insert("92".into(), "Prior".into());
        let Some(map) = k.compiled() else {
            panic!("compile")
        };
        assert!(map.key_get_syms_by_level(49u32.into(), 0, 0).is_empty());
        assert_eq!(
            map.key_get_syms_by_level(775u32.into(), 0, 0)[0].raw(),
            0xff56
        );
        assert_eq!(
            map.key_get_syms_by_level(100u32.into(), 0, 0)[0].raw(),
            0xff55
        );
        assert!(k.disabled(41));
        k.remap.remove("41");
        assert!(!k.disabled(41));
    }
    #[test]
    fn jis() {
        let mut k=Keyboard::from_debian("XKBMODEL=\"pc105\"\nXKBLAYOUT=\"jp,ru,kr\"\nXKBVARIANT=\"OADG109A,,\"\nXKBOPTIONS=\"compose:menu\"");
        assert_eq!(k.layouts, ["jp", "ru", "kr"]);
        assert_eq!(k.model, "pc105");
        assert_eq!(k.options, "compose:menu");
        k.remap.insert("92".into(), "ISO_Level3_Shift".into());
        k.remap.insert("94".into(), "F13".into());
        let Some(map) = k.compiled() else {
            panic!("compile JIS")
        };
        for (code, sym) in [(100u32, "ISO_Level3_Shift"), (102, "F13")] {
            assert_eq!(
                xkb::keysym_get_name(map.key_get_syms_by_level(code.into(), 0, 0)[0]),
                sym
            );
        }
        let mut state = xkb::State::new(&map);
        state.update_key(100u32.into(), xkb::KeyDirection::Down);
        assert!(state.mod_name_is_active("Mod5", xkb::STATE_MODS_EFFECTIVE));
    }
}
