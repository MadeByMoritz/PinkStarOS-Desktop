// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Debian keyboard defaults and per-key XKB overrides.
use crate::Keyboard;
use xkbcommon::xkb;

pub fn symbol_name(sym: u32) -> Option<String> {
    let name = xkb::keysym_get_name(xkb::Keysym::new(sym));
    (!name.is_empty() && !name.starts_with("0x") && name != "NoSymbol").then_some(name)
}
impl Keyboard {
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
        for (code, target) in &self.remap {
            let Some(raw) = code.parse::<u32>().ok().filter(|n| *n <= 767) else {
                continue;
            };
            let Some(name) = map.key_get_name((raw + 8).into()) else {
                continue;
            };
            if target.is_empty()
                || !target
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                || xkb::keysym_from_name(target, xkb::KEYSYM_NO_FLAGS).raw() == 0
            {
                continue;
            }
            extra.push_str(&format!("\nreplace key <{name}> {{ [ {target} ] }};"));
        }
        text.insert_str(end, &extra);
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
        (1..=255)
            .filter_map(|code| {
                let id = (code + 8).into();
                let name = map.key_get_name(id)?;
                let symbols = (0..map.num_layouts())
                    .filter_map(|group| {
                        map.key_get_syms_by_level(id, group, 0)
                            .first()
                            .copied()
                            .map(xkb::keysym_get_name)
                    })
                    .collect::<Vec<_>>()
                    .join(" / ");
                Some((code, format!("{code} · {name}  {symbols}")))
            })
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jis() {
        let mut k=Keyboard::from_debian("XKBMODEL=\"pc105\"\nXKBLAYOUT=\"jp,ru,kr\"\nXKBVARIANT=\"OADG109A,,\"\nXKBOPTIONS=\"compose:menu\"");
        assert_eq!(k.layouts, ["jp", "ru", "kr"]);
        assert_eq!(k.model, "pc105");
        assert_eq!(k.options, "compose:menu");
        k.remap.insert("92".into(), "ISO_Level3_Shift".into());
        k.remap.insert("94".into(), "F13".into());
        let map = k.compiled().unwrap();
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
