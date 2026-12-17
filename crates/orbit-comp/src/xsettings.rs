// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! XSETTINGS manager for X11 programs on XWayland.
//!
//! GTK, Qt and other X11 toolkits read their theme, fonts and cursor from
//! the XSETTINGS selection `_XSETTINGS_S0` (freedesktop XSETTINGS
//! specification). Without a manager they fall back to `settings.ini`. The
//! compositor owns the selection on its XWayland screen through an own X
//! connection, which sits in the event loop as a file descriptor: no thread,
//! no timer. When a value changes (cursor theme in `compositor.toml`,
//! animations in `desktop.toml`), the property is rewritten with a new
//! serial and all X11 programs follow.
//!
//! The values follow docs/THEMES.md. X11 programs see the pixels of the
//! screen, so `Xft/DPI` tells them how large to draw. Programs older than
//! XSETTINGS, Qt and Electron read the same from the resources of the root
//! window.

use std::os::fd::AsFd;

use orbit_settings::ThemeChoice;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, Mode, PostAction};
use tracing::{debug, info, warn};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, PropMode, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

use crate::state::Comp;

/// One XSETTINGS value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Int(i32),
    Str(String),
}

/// The settings to publish, in a stable order.
pub fn settings(
    theme: ThemeChoice,
    cursor_theme: &str,
    cursor_size: u32,
    animations: bool,
    scale: f64,
    font_scale: f64,
) -> Vec<(String, Value)> {
    let s = |v: &str| Value::Str(v.to_owned());
    // GTK 3 only enlarges everything by whole numbers; what is left over
    // goes into the size of the text.
    let whole = scale.floor().max(1.0);
    let dpi = |scale: f64| Value::Int((96.0 * 1024.0 * scale).round() as i32);
    vec![
        ("Net/ThemeName".into(), s(theme.toolkit_name())),
        ("Net/IconThemeName".into(), s("PinkStarOS")),
        ("Net/CursorBlink".into(), Value::Int(1)),
        ("Net/EnableEventSounds".into(), Value::Int(0)),
        ("Gtk/CursorThemeName".into(), s(cursor_theme)),
        (
            "Gtk/CursorThemeSize".into(),
            Value::Int((f64::from(cursor_size) * scale).round() as i32),
        ),
        ("Gtk/FontName".into(), s("Moritz Beat 10.5")),
        ("Gtk/MonospaceFontName".into(), s("Moritz Code 10.5")),
        ("Gtk/DecorationLayout".into(), s(":minimize,maximize,close")),
        ("Gtk/OverlayScrolling".into(), Value::Int(0)),
        (
            "Gtk/EnableAnimations".into(),
            Value::Int(i32::from(animations)),
        ),
        ("Gdk/WindowScalingFactor".into(), Value::Int(whole as i32)),
        ("Gdk/UnscaledDPI".into(), dpi(scale / whole * font_scale)),
        ("Xft/DPI".into(), dpi(scale * font_scale)),
        ("Xft/Antialias".into(), Value::Int(1)),
        ("Xft/Hinting".into(), Value::Int(1)),
        ("Xft/HintStyle".into(), s("hintslight")),
        ("Xft/RGBA".into(), s("none")),
    ]
}

/// The same for programs that read the resources of the root window.
fn resources(values: &[(String, Value)]) -> String {
    let mut out = String::new();
    for (key, value) in values {
        let line = match (key.as_str(), value) {
            ("Xft/DPI", Value::Int(dpi)) => format!("Xft.dpi:\t{}\n", dpi / 1024),
            ("Gtk/CursorThemeSize", Value::Int(size)) => format!("Xcursor.size:\t{size}\n"),
            ("Gtk/CursorThemeName", Value::Str(name)) if !name.is_empty() => {
                format!("Xcursor.theme:\t{name}\n")
            }
            _ => continue,
        };
        out.push_str(&line);
    }
    out
}

fn pad4(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// Encode settings as the `_XSETTINGS_SETTINGS` property (little endian).
/// Every value carries `serial` as its last-change serial.
pub fn encode(settings: &[(String, Value)], serial: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(0); // LSBFirst
    out.extend_from_slice(&[0, 0, 0]);
    out.extend_from_slice(&serial.to_le_bytes());
    out.extend_from_slice(&(settings.len() as u32).to_le_bytes());
    for (name, value) in settings {
        let kind = match value {
            Value::Int(_) => 0u8,
            Value::Str(_) => 1,
        };
        out.push(kind);
        out.push(0);
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        pad4(&mut out);
        out.extend_from_slice(&serial.to_le_bytes());
        match value {
            Value::Int(v) => out.extend_from_slice(&v.to_le_bytes()),
            Value::Str(text) => {
                out.extend_from_slice(&(text.len() as u32).to_le_bytes());
                out.extend_from_slice(text.as_bytes());
                pad4(&mut out);
            }
        }
    }
    out
}

/// The running manager.
pub struct XSettings {
    conn: RustConnection,
    root: u32,
    window: u32,
    property: u32,
    serial: u32,
    current: Vec<(String, Value)>,
}

impl XSettings {
    fn connect(display: u32, values: Vec<(String, Value)>) -> Result<Self, String> {
        let (conn, screen) = RustConnection::connect(Some(&format!(":{display}")))
            .map_err(|e| format!("cannot connect to :{display}: {e}"))?;
        let root = conn
            .setup()
            .roots
            .get(screen)
            .map(|s| s.root)
            .ok_or("X screen missing")?;
        let err = |e: &dyn std::fmt::Display| e.to_string();
        let atom = |name: &str| -> Result<u32, String> {
            Ok(conn
                .intern_atom(false, name.as_bytes())
                .map_err(|e| err(&e))?
                .reply()
                .map_err(|e| err(&e))?
                .atom)
        };
        let selection = atom(&format!("_XSETTINGS_S{screen}"))?;
        let property = atom("_XSETTINGS_SETTINGS")?;
        let manager = atom("MANAGER")?;
        let window = conn.generate_id().map_err(|e| err(&e))?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            root,
            -1,
            -1,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().override_redirect(1),
        )
        .map_err(|e| err(&e))?;
        let mut this = Self {
            conn,
            root,
            window,
            property,
            serial: 0,
            current: values,
        };
        this.write()?;
        this.conn
            .set_selection_owner(window, selection, x11rb::CURRENT_TIME)
            .map_err(|e| err(&e))?;
        let owner = this
            .conn
            .get_selection_owner(selection)
            .map_err(|e| err(&e))?
            .reply()
            .map_err(|e| err(&e))?
            .owner;
        if owner != window {
            return Err("another XSETTINGS manager owns the selection".into());
        }
        let event = ClientMessageEvent::new(32, root, manager, [0, selection, window, 0, 0]);
        this.conn
            .send_event(false, root, EventMask::STRUCTURE_NOTIFY, event)
            .map_err(|e| err(&e))?;
        this.conn.flush().map_err(|e| err(&e))?;
        Ok(this)
    }

    fn write(&mut self) -> Result<(), String> {
        let data = encode(&self.current, self.serial);
        self.conn
            .change_property(
                PropMode::REPLACE,
                self.window,
                self.property,
                self.property,
                8,
                data.len() as u32,
                &data,
            )
            .map_err(|e| e.to_string())?;
        let resources = resources(&self.current);
        self.conn
            .change_property(
                PropMode::REPLACE,
                self.root,
                AtomEnum::RESOURCE_MANAGER,
                AtomEnum::STRING,
                8,
                resources.len() as u32,
                resources.as_bytes(),
            )
            .map_err(|e| e.to_string())?;
        self.conn.flush().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Publish new values if they differ.
    pub fn update(&mut self, values: Vec<(String, Value)>) {
        if values == self.current {
            return;
        }
        self.current = values;
        self.serial = self.serial.wrapping_add(1);
        match self.write() {
            Ok(()) => debug!(serial = self.serial, "XSETTINGS updated"),
            Err(e) => warn!("cannot update XSETTINGS: {e}"),
        }
    }

    /// Become the XSETTINGS manager of XWayland display `display`.
    pub fn start(comp: &mut Comp, x_display: u32) {
        let values = comp.xsettings_values();
        let this = match Self::connect(x_display, values) {
            Ok(this) => this,
            Err(e) => {
                warn!("XSETTINGS not available: {e}");
                return;
            }
        };
        // A duplicate of the socket wakes the loop; reading goes through
        // the connection itself.
        let fd = match this.conn.stream().as_fd().try_clone_to_owned() {
            Ok(fd) => fd,
            Err(e) => {
                warn!("XSETTINGS not available: {e}");
                return;
            }
        };
        let source = Generic::new(fd, Interest::READ, Mode::Level);
        let inserted = comp.lh.insert_source(source, |_, _, comp| {
            let Some(xs) = comp.xsettings.as_mut() else {
                return Ok(PostAction::Remove);
            };
            loop {
                match xs.conn.poll_for_event() {
                    Ok(Some(Event::SelectionClear(_))) => {
                        info!("another program took over XSETTINGS");
                        comp.xsettings = None;
                        return Ok(PostAction::Remove);
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => return Ok(PostAction::Continue),
                    Err(e) => {
                        debug!("XSETTINGS connection closed: {e}");
                        comp.xsettings = None;
                        return Ok(PostAction::Remove);
                    }
                }
            }
        });
        match inserted {
            Ok(_) => {
                info!(x_display, "XSETTINGS manager running");
                comp.xsettings = Some(this);
            }
            Err(e) => warn!("XSETTINGS not available: {e}"),
        }
    }
}

impl Comp {
    /// Hands the look on to programs of other makers when it changed.
    pub fn tell_toolkits(&mut self) {
        // Tests and the login screen leave the settings of the user alone.
        if self.greeter || matches!(self.backend, crate::backend::Backend::Headless(_)) {
            return;
        }
        let look = crate::toolkits::Look::new(
            &self.settings.desktop,
            self.config.cursor.size,
            self.pointer_settings().double_click_ms,
        );
        if self.told_look.as_ref() != Some(&look) {
            self.told_look = Some(look.clone());
            crate::toolkits::tell(look);
        }
        // Without a proxy here the settings of others stay as they are.
        let proxy = &self.settings.desktop.proxy;
        if self.told_proxy != *proxy {
            self.told_proxy = proxy.clone();
            crate::toolkits::tell_proxy(proxy.clone());
        }
    }

    pub fn xsettings_values(&self) -> Vec<(String, Value)> {
        let mut values = settings(
            self.settings.desktop.appearance.theme,
            self.cursor.theme_name(),
            self.config.cursor.size,
            self.animations_enabled(),
            self.x11_scale,
            self.settings.desktop.appearance.font_scale,
        );
        let ms = self.pointer_settings().double_click_ms;
        values.push(("Net/DoubleClickTime".into(), Value::Int(ms as i32)));
        values
    }

    /// Publish changed values to X11 programs.
    pub fn refresh_xsettings(&mut self) {
        self.tell_toolkits();
        let values = self.xsettings_values();
        if let Some(xs) = self.xsettings.as_mut() {
            xs.update(values);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_follows_the_specification() {
        let data = encode(
            &[
                ("Xft/DPI".into(), Value::Int(98304)),
                ("Net/ThemeName".into(), Value::Str("Pink".into())),
            ],
            7,
        );
        let mut expected = vec![0, 0, 0, 0, 7, 0, 0, 0, 2, 0, 0, 0];
        // Integer: type, pad, name length 7, "Xft/DPI" + 1 pad, serial, value.
        expected.extend_from_slice(&[0, 0, 7, 0]);
        expected.extend_from_slice(b"Xft/DPI\0");
        expected.extend_from_slice(&[7, 0, 0, 0]);
        expected.extend_from_slice(&98304i32.to_le_bytes());
        // String: name length 13 padded to 16, serial, length 4, "Pink".
        expected.extend_from_slice(&[1, 0, 13, 0]);
        expected.extend_from_slice(b"Net/ThemeName\0\0\0");
        expected.extend_from_slice(&[7, 0, 0, 0, 4, 0, 0, 0]);
        expected.extend_from_slice(b"Pink");
        assert_eq!(data, expected);
        assert!(data.len().is_multiple_of(4));
    }

    #[test]
    fn values_follow_settings() {
        let on = settings(ThemeChoice::Classic, "PinkStarOS", 24, true, 1.0, 1.0);
        let off = settings(ThemeChoice::Oled, "Other", 32, false, 2.5, 1.0);
        let get = |list: &[(String, Value)], key: &str| {
            list.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
        };
        assert_eq!(get(&on, "Gtk/EnableAnimations"), Some(Value::Int(1)));
        assert_eq!(get(&off, "Gtk/EnableAnimations"), Some(Value::Int(0)));
        assert_eq!(
            get(&off, "Gtk/CursorThemeName"),
            Some(Value::Str("Other".into()))
        );
        // Two and a half times: everything twice, text a quarter more.
        assert_eq!(get(&off, "Gtk/CursorThemeSize"), Some(Value::Int(80)));
        assert_eq!(get(&off, "Gdk/WindowScalingFactor"), Some(Value::Int(2)));
        assert_eq!(get(&off, "Gdk/UnscaledDPI"), Some(Value::Int(122_880)));
        assert_eq!(get(&off, "Xft/DPI"), Some(Value::Int(245_760)));
        assert_eq!(
            resources(&off),
            "Xcursor.theme:\tOther\nXcursor.size:\t80\nXft.dpi:\t240\n"
        );
        assert_eq!(get(&on, "Xft/DPI"), Some(Value::Int(98304)));
    }
}
