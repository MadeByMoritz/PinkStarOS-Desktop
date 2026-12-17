// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Screens: which are connected, how the user set them up, and changing
//! that while the desktop runs.
//!
//! Every connected screen is a [`Head`]. A head has one of three roles:
//! part of the desktop (mapped into the global space, with its own
//! workspace and `wl_output`), mirror of another head (it shows that head's
//! picture and is otherwise invisible to windows, pointer and clients) or
//! off. Turning a head off or into a mirror is, for windows and clients,
//! the same as unplugging it: its windows move to a remaining screen and
//! come back when it returns.
//!
//! All changes, whether from IPC, `compositor.toml` or hotplug, go through the same steps: [`plan`] checks the wish against
//! what the screens can do, the backend switches modes (the only step that
//! can fail on hardware, and it is undone if it does), then
//! [`Comp::reconcile_outputs`] makes the space match the roles.

use orbit_ipc::{Event, HeadInfo, ModeInfo, OutputOp};
use smithay::desktop::layer_map_for_output;
use smithay::output::{Mode, Output, Scale};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::utils::Transform;
use tracing::{info, warn};

use crate::colour::screen::{Screen, Wish};
use crate::config::{snap_scale, Config, ModeSpec, OutputConfig, SCALE_RANGE};
use crate::layout::Rect;
use crate::state::Comp;

/// Identity of a screen from its EDID, `MAKE/MODEL/SERIAL`. Backends that
/// read an EDID put it into the user data of the output before
/// [`Comp::add_output`]; virtual outputs have none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenId(pub String);

/// How long the `wl_output` of a screen that left the desktop stays
/// bindable. Clients that were just told about it may still bind it; a
/// global removed at once would get them a protocol error.
const GLOBAL_LINGER: std::time::Duration = std::time::Duration::from_secs(5);

/// What a head does at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Off,
    /// Part of the desktop.
    Desktop,
    /// Shows the picture of the head with this index.
    Mirror(usize),
}

/// A connected screen.
pub struct Head {
    pub output: Output,
    /// `wl_output` global, present while the head is part of the desktop.
    global: Option<GlobalId>,
    /// The user wants the screen on.
    pub enabled: bool,
    /// The user wants it to show the picture of this screen.
    pub mirror: Option<String>,
    /// Own position; `None` until the head was placed for the first time.
    pub x: Option<i32>,
    pub y: i32,
    /// Own scale (a mirror is drawn at whatever fits its source).
    pub scale: f64,
    pub rotation: u16,
    /// The user wants the panel here.
    pub primary: bool,
    pub colours: Wish,
    /// EDID identity, empty when unknown.
    pub edid: String,
    pub role: Role,
    /// The backend drives the screen (it is not switched off).
    powered: bool,
}

/// The settings of a head that the user can change.
#[derive(Debug, Clone, PartialEq)]
pub struct HeadState {
    pub enabled: bool,
    pub mirror: Option<String>,
    pub mode: Mode,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub rotation: u16,
    pub primary: bool,
}

/// What [`plan`] needs to know about a head.
#[derive(Debug, Clone, PartialEq)]
pub struct HeadFacts {
    pub name: String,
    pub modes: Vec<Mode>,
    pub state: HeadState,
}

/// A mode as someone asks for it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ModeWish {
    /// One of the modes the head announced.
    Exact(Mode),
    /// By size and, perhaps, rate, as files and scripts write it.
    Spec(ModeSpec),
    /// A mode the screen did not announce (not supported).
    #[default]
    Custom,
}

/// A wish for one head; `None` leaves that setting as it is.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeadChange {
    pub name: String,
    pub enabled: Option<bool>,
    pub mode: Option<ModeWish>,
    pub position: Option<(i32, i32)>,
    pub scale: Option<f64>,
    pub mirror: Option<Option<String>>,
    /// Degrees clockwise: 0, 90, 180 or 270.
    pub rotation: Option<u16>,
    pub primary: Option<bool>,
    /// Variable refresh rate is not supported, so only `false` passes.
    pub adaptive_sync: Option<bool>,
}

impl HeadChange {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            ..Self::default()
        }
    }
}

/// Namespace of the shell's bar.
pub const PANEL: &str = "orbit-panel";

/// Logical size of a mode at a scale, on a screen turned by `rotation`
/// degrees.
pub fn logical_size(mode: Mode, scale: f64, rotation: u16) -> (i32, i32) {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let size = transform(rotation).transform_size(mode.size);
    (
        (f64::from(size.w) / scale).round() as i32,
        (f64::from(size.h) / scale).round() as i32,
    )
}

/// What the picture needs on a screen that is turned clockwise.
pub fn transform(rotation: u16) -> Transform {
    match rotation {
        90 => Transform::_90,
        180 => Transform::_180,
        270 => Transform::_270,
        _ => Transform::Normal,
    }
}

fn rect_of(state: &HeadState) -> Rect {
    let (w, h) = logical_size(state.mode, state.scale, state.rotation);
    Rect::new(state.x, state.y, w, h)
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// The role of every head, given what the user wants: `(enabled, mirror)`
/// by name. A mirror needs a source that is on and no mirror itself; without
/// one the head joins the desktop. At least one head is always part of the
/// desktop, even if every one was switched off, so the session stays usable
/// when the last other screen is unplugged.
pub fn roles(wishes: &[(&str, bool, Option<&str>)]) -> Vec<Role> {
    let mut roles: Vec<Role> = wishes
        .iter()
        .map(|(name, enabled, mirror)| {
            if !enabled {
                return Role::Off;
            }
            let source = mirror.and_then(|source| {
                wishes
                    .iter()
                    .position(|(n, on, m)| *n == source && n != name && *on && m.is_none())
            });
            match source {
                Some(index) => Role::Mirror(index),
                None => Role::Desktop,
            }
        })
        .collect();
    if !roles.contains(&Role::Desktop) {
        if let Some(first) = roles.first_mut() {
            *first = Role::Desktop;
        }
    }
    roles
}

fn roles_of(facts: &[HeadFacts]) -> Vec<Role> {
    let wishes: Vec<(&str, bool, Option<&str>)> = facts
        .iter()
        .map(|f| (f.name.as_str(), f.state.enabled, f.state.mirror.as_deref()))
        .collect();
    roles(&wishes)
}

fn mode_text(mode: Mode) -> String {
    orbit_ipc::format_mode(mode.size.w, mode.size.h, Some(mode.refresh))
}

/// Nobody asked for a place, but a screen grew, or came back to one that is
/// taken by now: what overlaps moves to the right. Screens that stayed part
/// of the desktop keep their order and go before those that join it.
fn make_room(before: &[HeadFacts], after: &mut [HeadFacts], roles: &[Role]) {
    let old_roles = roles_of(before);
    let stayed = |name: &str| {
        before
            .iter()
            .zip(&old_roles)
            .any(|(h, r)| h.name == name && *r == Role::Desktop)
    };
    let mut order: Vec<usize> = (0..after.len())
        .filter(|i| roles.get(*i) == Some(&Role::Desktop))
        .collect();
    order.sort_by_key(|i| (!stayed(&after[*i].name), after[*i].state.x));
    let mut placed: Vec<Rect> = Vec::new();
    for i in order {
        let state = &mut after[i].state;
        if placed.iter().any(|p| overlap(rect_of(state), *p)) {
            state.x = placed.iter().map(Rect::right).max().unwrap_or(0);
        }
        placed.push(rect_of(state));
    }
}

/// Check `changes` against the heads and work out the state each head
/// would have. Nothing is touched; an error says what is wrong with the
/// wish.
pub fn plan(heads: &[HeadFacts], changes: &[HeadChange]) -> Result<Vec<HeadFacts>, String> {
    let mut result = heads.to_vec();
    for (i, change) in changes.iter().enumerate() {
        if changes[..i].iter().any(|c| c.name == change.name) {
            return Err(format!("screen '{}' is configured twice", change.name));
        }
        let head = result
            .iter_mut()
            .find(|h| h.name == change.name)
            .ok_or_else(|| format!("no screen '{}'", change.name))?;
        let name = &change.name;
        if let Some(enabled) = change.enabled {
            head.state.enabled = enabled;
        }
        if let Some(rotation) = change.rotation {
            if !matches!(rotation, 0 | 90 | 180 | 270) {
                return Err(format!("'{name}' cannot be turned by {rotation} degrees"));
            }
            head.state.rotation = rotation;
        }
        if change.adaptive_sync == Some(true) {
            return Err(format!("'{name}': variable refresh rate is not supported"));
        }
        match change.mode {
            None => {}
            Some(ModeWish::Exact(mode)) => {
                if !head.modes.contains(&mode) {
                    return Err(format!("'{name}' has no mode {}", mode_text(mode)));
                }
                head.state.mode = mode;
            }
            Some(ModeWish::Spec(spec)) => {
                let list: Vec<(i32, i32, i32)> = head
                    .modes
                    .iter()
                    .map(|m| (m.size.w, m.size.h, m.refresh))
                    .collect();
                let (w, h, refresh) = spec
                    .pick(&list)
                    .ok_or_else(|| format!("'{name}' has no mode {}", spec.text()))?;
                head.state.mode = Mode {
                    size: (w, h).into(),
                    refresh,
                };
            }
            Some(ModeWish::Custom) => {
                return Err(format!(
                    "'{name}': only the modes the screen announces can be set"
                ));
            }
        }
        if let Some(scale) = change.scale {
            if !scale.is_finite() || !(SCALE_RANGE.0..=SCALE_RANGE.1).contains(&scale) {
                return Err(format!(
                    "'{name}': scale {scale} is out of range {} to {}",
                    SCALE_RANGE.0, SCALE_RANGE.1
                ));
            }
            head.state.scale = snap_scale(scale);
        }
        if let Some((x, y)) = change.position {
            if x.abs() > 65_535 || y.abs() > 65_535 {
                return Err(format!("'{name}': position {x},{y} is out of range"));
            }
            (head.state.x, head.state.y) = (x, y);
        }
        if let Some(mirror) = &change.mirror {
            head.state.mirror = mirror.clone();
        }
    }
    // There is one main screen.
    for change in changes {
        match change.primary {
            Some(true) => {
                for head in &mut result {
                    head.state.primary = head.name == change.name;
                }
            }
            Some(false) => {
                for head in result.iter_mut().filter(|h| h.name == change.name) {
                    head.state.primary = false;
                }
            }
            None => {}
        }
    }
    // Mirrors that were asked for must be possible; older wishes whose
    // source is gone or off simply rest.
    for change in changes {
        let Some(Some(source)) = &change.mirror else {
            continue;
        };
        let name = &change.name;
        if source == name {
            return Err(format!("'{name}' cannot mirror itself"));
        }
        let source_head = result
            .iter()
            .find(|h| &h.name == source)
            .ok_or_else(|| format!("'{name}' cannot mirror '{source}': no such screen"))?;
        if !source_head.state.enabled {
            return Err(format!(
                "'{name}' cannot mirror '{source}', which is switched off"
            ));
        }
    }
    for head in &result {
        let Some(source) = head.state.mirror.as_deref().filter(|_| head.state.enabled) else {
            continue;
        };
        let chained = result
            .iter()
            .any(|h| h.name == source && h.state.enabled && h.state.mirror.is_some());
        if chained {
            return Err(format!(
                "'{}' cannot mirror '{source}', which mirrors another screen itself",
                head.name
            ));
        }
    }
    if !result.is_empty() && !result.iter().any(|h| h.state.enabled) {
        return Err("at least one screen must stay on".into());
    }
    let roles = roles_of(&result);
    if changes.iter().all(|c| c.position.is_none()) {
        make_room(heads, &mut result, &roles);
    }
    let desktop: Vec<&HeadFacts> = result
        .iter()
        .zip(&roles)
        .filter(|(_, role)| **role == Role::Desktop)
        .map(|(head, _)| head)
        .collect();
    for (i, a) in desktop.iter().enumerate() {
        for b in &desktop[i + 1..] {
            if overlap(rect_of(&a.state), rect_of(&b.state)) {
                return Err(format!(
                    "'{}' and '{}' would overlap; place them side by side or mirror one",
                    a.name, b.name
                ));
            }
        }
    }
    Ok(result)
}

/// A sensible scale for a screen nobody configured yet, from its pixel
/// density. Screens that do not tell their size (or tell nonsense, like
/// projectors and many TVs) get 1.
pub fn default_scale(name: &str, mode: Mode, size_mm: (i32, i32)) -> f64 {
    let (w_mm, h_mm) = size_mm;
    if w_mm < 100 || h_mm < 60 || mode.size.w <= 0 || mode.size.h <= 0 {
        return 1.0;
    }
    let dpi = f64::from(mode.size.w) / (f64::from(w_mm) / 25.4);
    // 108 dpi is about where a classic desktop monitor sits. The screen of
    // a laptop is closer to the eyes: there 135 dpi look the same, and a
    // 14" Full HD panel keeps its size. Steps of a quarter keep text crisp
    // enough and are what the settings offer.
    let built_in = orbit_settings::internal_panel(name);
    let wanted = dpi / if built_in { 135.0 } else { 108.0 };
    let mut scale = 1.0;
    for step in [1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
        if wanted >= step {
            scale = step;
        }
    }
    // Never so large that the desktop gets smaller than 800 x 500.
    while scale > 1.0
        && (f64::from(mode.size.w) / scale < 800.0 || f64::from(mode.size.h) / scale < 500.0)
    {
        scale -= 0.25;
    }
    scale
}

/// Manufacturer, model and serial number from a raw EDID. The manufacturer
/// is the three letter PNP ID; the model is the monitor name if the EDID
/// has one, otherwise the product code.
pub fn parse_edid(edid: &[u8]) -> Option<(String, String, String)> {
    const HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];
    if edid.len() < 128 || edid[..8] != HEADER {
        return None;
    }
    let id = u16::from_be_bytes([edid[8], edid[9]]);
    let letter = |shift: u16| -> Option<char> {
        let n = ((id >> shift) & 0x1F) as u8;
        (1..=26).contains(&n).then(|| char::from(b'A' + n - 1))
    };
    let make: String = [letter(10)?, letter(5)?, letter(0)?].iter().collect();
    let product = u16::from_le_bytes([edid[10], edid[11]]);
    let serial_number = u32::from_le_bytes([edid[12], edid[13], edid[14], edid[15]]);
    let mut name = None;
    let mut serial = None;
    for descriptor in edid[54..126].as_chunks::<18>().0 {
        // Display descriptors start with three zero bytes and a tag.
        if descriptor[..3] != [0, 0, 0] {
            continue;
        }
        let text: String = descriptor[5..]
            .iter()
            .take_while(|b| **b != 0x0A && **b != 0)
            .filter(|b| b.is_ascii_graphic() || **b == b' ')
            .map(|b| char::from(*b))
            .collect();
        let text = text.trim().to_owned();
        if text.is_empty() {
            continue;
        }
        match descriptor[3] {
            0xFC => name = Some(text),
            0xFF => serial = Some(text),
            _ => {}
        }
    }
    let model = name.unwrap_or_else(|| format!("0x{product:04X}"));
    let serial = serial.unwrap_or_else(|| {
        if serial_number == 0 {
            String::new()
        } else {
            serial_number.to_string()
        }
    });
    Some((make, model, serial))
}

/// The identity `compositor.toml` remembers a screen by.
pub fn screen_id(make: &str, model: &str, serial: &str) -> String {
    // The parts never contain a slash after this, so the id splits cleanly.
    let clean = |s: &str| s.replace('/', "-");
    format!("{}/{}/{}", clean(make), clean(model), clean(serial))
}

fn mode_info(mode: Mode, preferred: Option<Mode>) -> ModeInfo {
    ModeInfo {
        width: mode.size.w,
        height: mode.size.h,
        refresh_mhz: mode.refresh,
        preferred: preferred == Some(mode),
    }
}

/// The modes of an output, largest first, without duplicates.
pub fn sorted_modes(output: &Output) -> Vec<Mode> {
    let mut modes = output.modes();
    modes.sort_by_key(|m| {
        (
            std::cmp::Reverse(i64::from(m.size.w) * i64::from(m.size.h)),
            std::cmp::Reverse(m.size.w),
            std::cmp::Reverse(m.refresh),
        )
    });
    modes.dedup();
    modes
}

/// The mode a newly connected screen should start in, so that the backend
/// can light it up in the right mode at once: the saved one if the screen
/// still offers it.
pub fn startup_mode(config: &Config, name: &str, edid: &str, modes: &[Mode]) -> Option<Mode> {
    let spec = config.output(name, edid)?.mode?;
    let list: Vec<(i32, i32, i32)> = modes
        .iter()
        .map(|m| (m.size.w, m.size.h, m.refresh))
        .collect();
    spec.pick(&list).map(|(w, h, refresh)| Mode {
        size: (w, h).into(),
        refresh,
    })
}

impl Head {
    fn mode(&self) -> Option<Mode> {
        self.output.current_mode().or(self.output.preferred_mode())
    }

    fn facts(&self) -> Option<HeadFacts> {
        Some(HeadFacts {
            name: self.output.name(),
            modes: sorted_modes(&self.output),
            state: HeadState {
                enabled: self.enabled,
                mirror: self.mirror.clone(),
                mode: self.mode()?,
                x: self.x.unwrap_or(0),
                y: self.y,
                scale: self.scale,
                rotation: self.rotation,
                primary: self.primary,
            },
        })
    }
}

impl Comp {
    pub fn head(&self, name: &str) -> Option<&Head> {
        self.heads.iter().find(|h| h.output.name() == name)
    }

    fn head_of(&self, output: &Output) -> Option<&Head> {
        self.heads.iter().find(|h| &h.output == output)
    }

    /// The main screen, which has the panel: the one the user chose, if it is
    /// there, otherwise the first.
    pub fn main_output(&self) -> Option<Output> {
        let desktop = || self.heads.iter().filter(|h| h.role == Role::Desktop);
        desktop()
            .find(|h| h.primary)
            .or_else(|| desktop().next())
            .map(|h| h.output.clone())
    }

    /// The panel belongs to the main screen. On any other it is told to
    /// close; it opens again, and then in the right place.
    fn gather_panels(&self) {
        let main = self.main_output();
        for output in self.space.outputs().filter(|o| Some(*o) != main.as_ref()) {
            let map = layer_map_for_output(output);
            for layer in map.layers().filter(|l| l.namespace() == PANEL) {
                layer.layer_surface().send_close();
            }
        }
    }

    /// The head whose picture `output` shows, if it is a mirror.
    pub fn mirror_source(&self, output: &Output) -> Option<Output> {
        match self.head_of(output)?.role {
            Role::Mirror(index) => self.heads.get(index).map(|h| h.output.clone()),
            _ => None,
        }
    }

    /// The outputs that show the picture of `output`.
    pub fn mirrors_of(&self, output: &Output) -> Vec<Output> {
        let Some(index) = self.heads.iter().position(|h| &h.output == output) else {
            return Vec::new();
        };
        self.heads
            .iter()
            .filter(|h| h.role == Role::Mirror(index))
            .map(|h| h.output.clone())
            .collect()
    }

    /// A mirroring output by name (it is not part of the space).
    pub fn mirror_output(&self, name: &str) -> Option<Output> {
        self.head(name)
            .filter(|h| matches!(h.role, Role::Mirror(_)))
            .map(|h| h.output.clone())
    }

    /// Every output that gets frames: the desktop and its mirrors.
    pub fn rendered_outputs(&self) -> Vec<Output> {
        self.heads
            .iter()
            .filter(|h| h.role != Role::Off)
            .map(|h| h.output.clone())
            .collect()
    }

    /// How a mirror shows its source: the factor between the pixels of the
    /// source and its own, and where the picture starts so it sits in the
    /// middle. `None` if `output` is no mirror.
    pub fn mirror_fit(&self, output: &Output) -> Option<(Output, f64, (i32, i32))> {
        let source = self.mirror_source(output)?;
        let from = crate::render::output_physical_size(&source);
        let to = crate::render::output_physical_size(output);
        if from.w <= 0 || from.h <= 0 {
            return None;
        }
        let k = (f64::from(to.w) / f64::from(from.w)).min(f64::from(to.h) / f64::from(from.h));
        let dx = ((f64::from(to.w) - f64::from(from.w) * k) / 2.0).round() as i32;
        let dy = ((f64::from(to.h) - f64::from(from.h) * k) / 2.0).round() as i32;
        Some((source, k, (dx, dy)))
    }

    fn head_facts(&self) -> Vec<HeadFacts> {
        self.heads.iter().filter_map(Head::facts).collect()
    }

    /// A screen was connected (called by the backends). Its saved setup is
    /// applied if it is known; otherwise it goes to the right of the others
    /// in the mode it prefers and with a scale that fits its pixel density.
    pub fn add_output(&mut self, output: &Output) {
        let name = output.name();
        if self.head(&name).is_some() {
            warn!(output = %name, "output connected twice, ignored");
            return;
        }
        let edid = output
            .user_data()
            .get::<ScreenId>()
            .map(|id| id.0.clone())
            .unwrap_or_default();
        let saved = self.config.output(&name, &edid).cloned();
        let modes = sorted_modes(output);
        if let Some(mode) = startup_mode(&self.config, &name, &edid, &modes) {
            if output.current_mode() != Some(mode) {
                match crate::backend::set_output_mode(self, output, mode) {
                    Ok(()) => output.change_current_state(Some(mode), None, None, None),
                    Err(e) => warn!(output = %name, "saved mode not set: {e}"),
                }
            }
        }
        let physical = output.physical_properties().size;
        let scale = saved.as_ref().and_then(|c| c.scale).unwrap_or_else(|| {
            match output.current_mode() {
                // Virtual outputs have no size; they keep the scale they
                // were created with.
                Some(mode) if physical.w > 0 && physical.h > 0 => {
                    default_scale(&name, mode, (physical.w, physical.h))
                }
                _ => output.current_scale().fractional_scale(),
            }
        });
        info!(
            output = %name,
            known = saved.is_some(),
            edid = %edid,
            scale,
            "screen connected"
        );
        self.heads.push(Head {
            output: output.clone(),
            global: None,
            enabled: saved.as_ref().is_none_or(|c| c.enabled),
            mirror: saved.as_ref().and_then(|c| c.mirror.clone()),
            x: saved.as_ref().and_then(|c| c.x),
            y: saved.as_ref().and_then(|c| c.y).unwrap_or(0),
            scale: snap_scale(scale),
            rotation: saved.as_ref().map_or(0, |c| c.rotation),
            primary: saved.as_ref().is_some_and(|c| c.primary),
            colours: saved.map(|c| c.colours).unwrap_or_default(),
            edid,
            role: Role::Off,
            // Backends light a screen up when they find it.
            powered: true,
        });
        self.reconcile_outputs();
        self.refresh_colours();
        self.outputs_changed();
    }

    /// A screen was disconnected (called by the backends).
    pub fn remove_output(&mut self, output: &Output) {
        let Some(index) = self.heads.iter().position(|h| &h.output == output) else {
            return;
        };
        let head = self.heads.remove(index);
        info!(output = %output.name(), "screen disconnected");
        self.stop_captures(&crate::capture::Shot::Output(output.clone()));
        // Indices in the roles are stale now; reconciling renews them
        // before anything looks at them.
        for h in &mut self.heads {
            h.role = Role::Off;
        }
        if let Some(global) = head.global {
            self.retire_global(global);
        }
        self.reconcile_outputs();
        self.outputs_changed();
    }

    fn retire_global(&mut self, global: GlobalId) {
        self.dh.disable_global::<Comp>(global.clone());
        let mut global = Some(global);
        let timer =
            self.lh
                .insert_source(Timer::from_duration(GLOBAL_LINGER), move |_, _, comp| {
                    if let Some(global) = global.take() {
                        comp.dh.remove_global::<Comp>(global);
                    }
                    TimeoutAction::Drop
                });
        if timer.is_err() {
            warn!("cannot schedule the removal of an output global");
        }
    }

    /// Make the space, the `wl_output` globals and the power state of the
    /// screens match what the heads say.
    pub(crate) fn reconcile_outputs(&mut self) {
        let roles = {
            let names: Vec<String> = self.heads.iter().map(|h| h.output.name()).collect();
            let wishes: Vec<(&str, bool, Option<&str>)> = self
                .heads
                .iter()
                .zip(&names)
                .map(|(h, name)| (name.as_str(), h.enabled, h.mirror.as_deref()))
                .collect();
            roles(&wishes)
        };
        // Places for the desktop heads. A head without a position, or one
        // whose place is taken (its entry was made for another setup), goes
        // to the right of the others.
        let mut placed: Vec<Rect> = Vec::new();
        for (head, role) in self.heads.iter_mut().zip(&roles) {
            head.role = *role;
            if *role != Role::Desktop {
                continue;
            }
            let Some(mode) = head.mode() else {
                continue;
            };
            let (w, h) = logical_size(mode, head.scale, head.rotation);
            let free = head
                .x
                .map(|x| Rect::new(x, head.y, w, h))
                .filter(|r| !placed.iter().any(|p| overlap(*r, *p)));
            let rect = free.unwrap_or_else(|| {
                let x = placed.iter().map(Rect::right).max().unwrap_or(0);
                Rect::new(x, head.y, w, h)
            });
            head.x = Some(rect.x);
            placed.push(rect);
        }

        // New desktop heads first, so windows of heads that leave have a
        // screen to go to.
        let desktop: Vec<(Output, f64, (i32, i32), u16)> = self
            .heads
            .iter()
            .filter(|h| h.role == Role::Desktop)
            .map(|h| {
                let place = (h.x.unwrap_or(0), h.y);
                (h.output.clone(), h.scale, place, h.rotation)
            })
            .collect();
        for (output, scale, pos, rotation) in &desktop {
            output.change_current_state(
                None,
                Some(transform(*rotation)),
                Some(Scale::Fractional(*scale)),
                Some((*pos).into()),
            );
            if self.space.outputs().any(|o| o == output) {
                self.space.map_output(output, *pos);
                layer_map_for_output(output).arrange();
                continue;
            }
            let global = output.create_global::<Comp>(&self.dh);
            if let Some(head) = self.heads.iter_mut().find(|h| &h.output == output) {
                head.global = Some(global);
            }
            self.set_head_power(output, true);
            self.map_output(output);
        }
        let leaving: Vec<Output> = self
            .space
            .outputs()
            .filter(|o| !desktop.iter().any(|(d, ..)| d == *o))
            .cloned()
            .collect();
        for output in leaving {
            self.unmap_output(&output);
            let global = self
                .heads
                .iter_mut()
                .find(|h| h.output == output)
                .and_then(|h| h.global.take());
            if let Some(global) = global {
                self.retire_global(global);
            }
        }

        // Mirrors take over place and scale of their source: the picture is
        // built exactly as for the source and resized when drawn.
        let others: Vec<(Output, Role, u16)> = self
            .heads
            .iter()
            .filter(|h| h.role != Role::Desktop)
            .map(|h| (h.output.clone(), h.role, h.rotation))
            .collect();
        for (output, role, rotation) in others {
            if let Role::Mirror(index) = role {
                if let Some(source) = self.heads.get(index) {
                    output.change_current_state(
                        None,
                        Some(transform(rotation)),
                        Some(source.output.current_scale()),
                        Some(source.output.current_location()),
                    );
                }
            }
            self.set_head_power(&output, role != Role::Off);
        }

        self.follow_rotation();
        self.gather_panels();
        self.update_x11_scale();
        self.reconfigure_lock_surfaces();
        self.relayout_all();
        self.keep_pointer_on_outputs();
        for output in self.rendered_outputs() {
            crate::backend::reset_redraw(self, &output);
        }
        crate::backend::queue_redraw_all(self);
    }

    fn set_head_power(&mut self, output: &Output, on: bool) {
        let Some(head) = self.heads.iter_mut().find(|h| &h.output == output) else {
            return;
        };
        if head.powered == on {
            return;
        }
        head.powered = on;
        crate::backend::set_output_power(self, output, on);
    }

    /// Check a change without applying it.
    pub fn test_outputs(&self, changes: &[HeadChange]) -> Result<(), String> {
        plan(&self.head_facts(), changes).map(|_| ())
    }

    /// Apply a change to the screens. Either everything is applied or, if a
    /// screen refuses its new mode, nothing is. With `persist`, the new
    /// setup of every changed screen is written to `compositor.toml`.
    pub fn apply_outputs(&mut self, changes: &[HeadChange], persist: bool) -> Result<(), String> {
        let before = self.head_facts();
        let after = plan(&before, changes)?;
        let changed: Vec<&HeadFacts> = after
            .iter()
            .filter(|a| !before.iter().any(|b| b == *a))
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        // Modes first: the only step hardware can refuse.
        let mut switched: Vec<(Output, Mode)> = Vec::new();
        for target in &changed {
            let Some(output) = self.head(&target.name).map(|h| h.output.clone()) else {
                continue;
            };
            let Some(old) = output.current_mode() else {
                continue;
            };
            if old == target.state.mode {
                continue;
            }
            if let Err(e) = crate::backend::set_output_mode(self, &output, target.state.mode) {
                for (output, old) in switched.into_iter().rev() {
                    if let Err(e) = crate::backend::set_output_mode(self, &output, old) {
                        warn!(output = %output.name(), "cannot restore the previous mode: {e}");
                    }
                }
                if let Err(e) = crate::backend::set_output_mode(self, &output, old) {
                    warn!(output = %output.name(), "cannot restore the previous mode: {e}");
                }
                crate::backend::queue_redraw_all(self);
                return Err(format!(
                    "'{}' did not accept {}: {e}",
                    target.name,
                    mode_text(target.state.mode)
                ));
            }
            switched.push((output, old));
        }
        let names: Vec<String> = changed.iter().map(|t| t.name.clone()).collect();
        for target in &changed {
            let Some(head) = self
                .heads
                .iter_mut()
                .find(|h| h.output.name() == target.name)
            else {
                continue;
            };
            head.enabled = target.state.enabled;
            head.mirror = target.state.mirror.clone();
            head.x = Some(target.state.x);
            head.y = target.state.y;
            head.scale = target.state.scale;
            head.rotation = target.state.rotation;
            head.primary = target.state.primary;
            head.output
                .change_current_state(Some(target.state.mode), None, None, None);
            info!(
                output = %target.name,
                enabled = target.state.enabled,
                mirror = ?target.state.mirror,
                mode = %mode_text(target.state.mode),
                x = target.state.x,
                y = target.state.y,
                scale = target.state.scale,
                "screen set up"
            );
        }
        for (output, _) in &switched {
            self.prepare_background(output);
        }
        self.reconcile_outputs();
        if persist {
            self.persist_outputs(&names);
        }
        self.outputs_changed();
        Ok(())
    }

    /// The `output <name> ...` action.
    pub fn run_output_action(&mut self, name: &str, op: &OutputOp) -> Result<(), String> {
        let mut change = HeadChange::new(name);
        if matches!(
            op,
            OutputOp::Hdr(_) | OutputOp::White(_) | OutputOp::Profile(_)
        ) {
            return self.change_colours(name, op);
        }
        match op {
            // Handled above.
            OutputOp::Hdr(_) | OutputOp::White(_) | OutputOp::Profile(_) => {}
            OutputOp::Mode {
                width,
                height,
                refresh_mhz,
            } => {
                change.mode = Some(ModeWish::Spec(ModeSpec {
                    width: *width,
                    height: *height,
                    refresh_mhz: *refresh_mhz,
                }));
            }
            OutputOp::Scale(thousandths) => change.scale = Some(f64::from(*thousandths) / 1000.0),
            OutputOp::Position(x, y) => change.position = Some((*x, *y)),
            OutputOp::Enable => change.enabled = Some(true),
            OutputOp::Disable => change.enabled = Some(false),
            OutputOp::Rotate(degrees) => change.rotation = Some(*degrees),
            OutputOp::Primary => change.primary = Some(true),
            OutputOp::Mirror(source) => {
                change.mirror = Some(source.clone());
                if source.is_some() {
                    change.enabled = Some(true);
                }
            }
        }
        self.apply_outputs(&[change], true)
    }

    /// HDR or the profile of one screen.
    fn change_colours(&mut self, name: &str, op: &OutputOp) -> Result<(), String> {
        let Some(head) = self.heads.iter_mut().find(|h| h.output.name() == name) else {
            return Err(format!("there is no screen '{name}'"));
        };
        let known = crate::colour::screen::known(&head.output);
        let mut wish = head.colours.clone();
        match op {
            OutputOp::Hdr(true) if known.hdr.is_none() => {
                return Err(format!("'{name}' does not show HDR"));
            }
            OutputOp::Hdr(on) => wish.hdr = *on,
            OutputOp::White(n) => wish.white = *n,
            OutputOp::Profile(p) => {
                wish.profile = p.clone();
                let test = Wish {
                    hdr: false,
                    ..wish.clone()
                };
                if let (_, Some(problem)) = Screen::new(&test, &known) {
                    return Err(problem);
                }
            }
            _ => {}
        }
        head.colours = wish;
        self.refresh_colours();
        self.persist_outputs(&[name.to_owned()]);
        self.outputs_changed();
        Ok(())
    }

    /// Apply what `compositor.toml` says about the connected screens (after
    /// a reload). Screens without an entry stay as they are.
    pub fn apply_output_config(&mut self) -> Result<(), String> {
        for head in &mut self.heads {
            let name = head.output.name();
            if let Some(saved) = self.config.output(&name, &head.edid) {
                head.colours = saved.colours.clone();
            }
        }
        self.refresh_colours();
        let mut changes = Vec::new();
        for head in &self.heads {
            let name = head.output.name();
            let Some(saved) = self.config.output(&name, &head.edid) else {
                continue;
            };
            let mut change = HeadChange::new(&name);
            change.enabled = Some(saved.enabled);
            change.mirror = Some(saved.mirror.clone());
            change.scale = saved.scale;
            if !(self.settings.rotation.is_some()
                && orbit_settings::internal_panel(&name)
                && head.role == Role::Desktop)
            {
                change.rotation = Some(saved.rotation);
            }
            change.primary = Some(saved.primary);
            if let Some(x) = saved.x {
                change.position = Some((x, saved.y.unwrap_or(head.y)));
            }
            // A mode the screen does not have is no reason to refuse the
            // rest of the file.
            let modes = sorted_modes(&head.output);
            match startup_mode(&self.config, &name, &head.edid, &modes) {
                Some(mode) => change.mode = Some(ModeWish::Exact(mode)),
                None if saved.mode.is_some() => {
                    warn!(output = %name, "config: the screen does not offer the saved mode")
                }
                None => {}
            }
            // A mirror whose source is not there rests, like at start.
            if let Some(Some(source)) = &change.mirror {
                let usable = self
                    .heads
                    .iter()
                    .any(|h| &h.output.name() == source && &name != source);
                if !usable {
                    change.mirror = None;
                }
            }
            changes.push(change);
        }
        self.apply_outputs(&changes, false)
    }

    /// The `[[output]]` entry that describes a head as it is now.
    fn output_entry(&self, head: &Head) -> Option<OutputConfig> {
        let mode = head.mode()?;
        Some(OutputConfig {
            name: head.output.name(),
            edid: (!head.edid.is_empty()).then(|| head.edid.clone()),
            scale: Some(head.scale),
            x: head.x,
            y: Some(head.y),
            mode: Some(ModeSpec {
                width: mode.size.w,
                height: mode.size.h,
                refresh_mhz: Some(mode.refresh),
            }),
            enabled: head.enabled,
            mirror: head.mirror.clone(),
            rotation: head.rotation,
            primary: head.primary,
            colours: head.colours.clone(),
        })
    }

    /// Remember the setup of the named heads in `compositor.toml`.
    fn persist_outputs(&mut self, names: &[String]) {
        let entries: Vec<OutputConfig> = names
            .iter()
            .filter_map(|n| self.head(n))
            .filter_map(|h| self.output_entry(h))
            .collect();
        for entry in &entries {
            self.config.set_output(entry.clone());
        }
        let Some(path) = self.config_path.clone() else {
            return;
        };
        let old = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                warn!(
                    "cannot store the screen setup, {} is unreadable: {e}",
                    path.display()
                );
                return;
            }
        };
        let mut text = old.clone();
        for entry in &entries {
            text = crate::config::set_output(&text, entry);
        }
        // The file must say exactly what is in effect; if editing it did
        // not get there (a file broken elsewhere), it is left alone.
        let (parsed, _) = crate::config::parse(&text);
        let faithful = entries.iter().all(|entry| {
            parsed.output(&entry.name, entry.edid.as_deref().unwrap_or("")) == Some(entry)
        });
        if !faithful {
            warn!(
                "cannot store the screen setup: {} cannot be edited safely",
                path.display()
            );
            return;
        }
        if text == old {
            return;
        }
        if let Err(e) = orbit_settings::atomic::write_atomic(&path, text.as_bytes()) {
            warn!("cannot store the screen setup in {}: {e}", path.display());
        }
    }

    /// Tell everyone who watches the screens that something changed.
    fn outputs_changed(&mut self) {
        self.ipc_broadcast(Event::OutputsChanged);
    }

    /// Every connected screen for IPC.
    pub fn head_infos(&self) -> Vec<HeadInfo> {
        self.heads
            .iter()
            .map(|head| {
                let shown = self.shown_state(head);
                let physical = head.output.physical_properties();
                let preferred = head.output.preferred_mode();
                // Virtual outputs carry placeholder names, not an EDID.
                let (make, model, serial) = if head.edid.is_empty() {
                    (String::new(), String::new(), String::new())
                } else {
                    (physical.make, physical.model, physical.serial_number)
                };
                HeadInfo {
                    name: head.output.name(),
                    description: head.output.description(),
                    make,
                    model,
                    serial,
                    edid: head.edid.clone(),
                    physical_width_mm: physical.size.w,
                    physical_height_mm: physical.size.h,
                    enabled: head.role != Role::Off,
                    mirror: match head.role {
                        Role::Mirror(index) => self.heads.get(index).map(|h| h.output.name()),
                        _ => None,
                    },
                    x: shown.0,
                    y: shown.1,
                    scale: shown.2,
                    rotation: head.rotation,
                    primary: self.main_output().is_some_and(|o| o == head.output),
                    hdr_capable: crate::colour::screen::known(&head.output).hdr.is_some(),
                    hdr: self
                        .colours_of
                        .get(&head.output.name())
                        .is_some_and(Screen::hdr),
                    white: head.colours.white,
                    profile: head.colours.profile.clone(),
                    mode: head.mode().map(|m| mode_info(m, preferred)),
                    modes: sorted_modes(&head.output)
                        .into_iter()
                        .map(|m| mode_info(m, preferred))
                        .collect(),
                }
            })
            .collect()
    }

    /// Position and scale as others see them: a mirror lies where its
    /// source lies, with the scale at which the source's desktop fills it.
    pub fn shown_state(&self, head: &Head) -> (i32, i32, f64) {
        match self.mirror_fit(&head.output) {
            Some((source, k, _)) => {
                let at = source.current_location();
                let scale = source.current_scale().fractional_scale() * k;
                (at.x, at.y, scale)
            }
            None => (head.x.unwrap_or(0), head.y, head.scale),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(w: i32, h: i32, hz: i32) -> Mode {
        Mode {
            size: (w, h).into(),
            refresh: hz * 1000,
        }
    }

    fn head(name: &str, x: i32) -> HeadFacts {
        HeadFacts {
            name: name.into(),
            modes: vec![
                mode(1920, 1080, 60),
                mode(1920, 1080, 75),
                mode(1280, 720, 60),
            ],
            state: HeadState {
                enabled: true,
                mirror: None,
                rotation: 0,
                primary: false,
                mode: mode(1920, 1080, 60),
                x,
                y: 0,
                scale: 1.0,
            },
        }
    }

    fn two() -> Vec<HeadFacts> {
        vec![head("A", 0), head("B", 1920)]
    }

    fn change(name: &str, f: impl FnOnce(&mut HeadChange)) -> HeadChange {
        let mut c = HeadChange::new(name);
        f(&mut c);
        c
    }

    #[test]
    fn plan_applies_scale_mode_and_position() {
        let changes = [
            change("A", |c| c.scale = Some(1.5)),
            change("B", |c| {
                c.mode = Some(ModeWish::Exact(mode(1280, 720, 60)));
                c.position = Some((1280, 0));
            }),
        ];
        let planned = plan(&two(), &changes).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(planned[0].state.scale, 1.5);
        assert_eq!(planned[1].state.mode, mode(1280, 720, 60));
        assert_eq!((planned[1].state.x, planned[1].state.y), (1280, 0));
        // Nothing asked for: nothing changes.
        assert_eq!(plan(&two(), &[]).ok(), Some(two()));
    }

    #[test]
    fn turning_a_panel_makes_room_without_turning_the_external_screen() {
        let mut panel = head("eDP-1", 0);
        panel.state.rotation = 90;
        let external = head("HDMI-A-1", 1080);
        let turn = change("eDP-1", |c| c.rotation = Some(0));
        let result = plan(&[panel, external], &[turn]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(result[0].state.rotation, 0);
        assert_eq!(result[1].state.rotation, 0);
        assert_eq!(result[1].state.x, 1920);
    }

    #[test]
    fn plan_finds_modes_by_size_and_rate() {
        let spec = |text: &str| ModeSpec::parse(text).map(ModeWish::Spec);
        let planned = plan(&two(), &[change("A", |c| c.mode = spec("1920x1080@75"))]);
        assert_eq!(
            planned.map(|p| p[0].state.mode).ok(),
            Some(mode(1920, 1080, 75))
        );
        // Without a rate the fastest one.
        let planned = plan(&two(), &[change("A", |c| c.mode = spec("1920x1080"))]);
        assert_eq!(
            planned.map(|p| p[0].state.mode).ok(),
            Some(mode(1920, 1080, 75))
        );
        assert!(plan(&two(), &[change("A", |c| c.mode = spec("3840x2160@60"))]).is_err());
    }

    #[test]
    fn plan_rejects_what_cannot_work() {
        let bad: Vec<(&str, Vec<HeadChange>)> = vec![
            ("unknown screen", vec![change("C", |c| c.scale = Some(1.0))]),
            (
                "twice",
                vec![
                    change("A", |c| c.scale = Some(1.0)),
                    change("A", |c| c.scale = Some(2.0)),
                ],
            ),
            (
                "scale too large",
                vec![change("A", |c| c.scale = Some(8.0))],
            ),
            (
                "scale too small",
                vec![change("A", |c| c.scale = Some(0.1))],
            ),
            ("scale nan", vec![change("A", |c| c.scale = Some(f64::NAN))]),
            (
                "foreign mode",
                vec![change("A", |c| {
                    c.mode = Some(ModeWish::Exact(mode(3840, 2160, 60)))
                })],
            ),
            (
                "custom mode",
                vec![change("A", |c| c.mode = Some(ModeWish::Custom))],
            ),
            ("rotation", vec![change("A", |c| c.rotation = Some(45))]),
            ("vrr", vec![change("A", |c| c.adaptive_sync = Some(true))]),
            (
                "all off",
                vec![
                    change("A", |c| c.enabled = Some(false)),
                    change("B", |c| c.enabled = Some(false)),
                ],
            ),
            (
                "overlap",
                vec![change("B", |c| c.position = Some((1000, 0)))],
            ),
            (
                "far away",
                vec![change("B", |c| c.position = Some((1_000_000, 0)))],
            ),
            (
                "mirror itself",
                vec![change("A", |c| c.mirror = Some(Some("A".into())))],
            ),
            (
                "mirror nobody",
                vec![change("A", |c| c.mirror = Some(Some("Z".into())))],
            ),
            (
                "mirror a screen that is off",
                vec![
                    change("A", |c| c.enabled = Some(false)),
                    change("B", |c| c.mirror = Some(Some("A".into()))),
                ],
            ),
            (
                "mirror each other",
                vec![
                    change("A", |c| c.mirror = Some(Some("B".into()))),
                    change("B", |c| c.mirror = Some(Some("A".into()))),
                ],
            ),
        ];
        for (what, changes) in bad {
            assert!(plan(&two(), &changes).is_err(), "{what} was accepted");
        }
        // Harmless values pass.
        let fine = [change("A", |c| {
            c.rotation = Some(0);
            c.adaptive_sync = Some(false);
        })];
        assert!(plan(&two(), &fine).is_ok());
    }

    #[test]
    fn screens_without_a_wished_place_make_room() {
        // A gets twice as wide at half the scale and pushes B aside.
        let planned = plan(&two(), &[change("A", |c| c.scale = Some(0.5))]);
        let planned = planned.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(planned[0].state.x, 0);
        assert_eq!(planned[1].state.x, 3840);
        // B mirrored A and lay anywhere; on its own again it goes beside.
        let mut heads = two();
        heads[1].state.mirror = Some("A".into());
        heads[1].state.x = 100;
        let planned = plan(&heads, &[change("B", |c| c.mirror = Some(None))]);
        let planned = planned.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((planned[0].state.x, planned[1].state.x), (0, 1920));
    }

    #[test]
    fn overlap_counts_logical_sizes() {
        // At scale 2 the left screen is only 960 wide.
        let changes = [
            change("A", |c| c.scale = Some(2.0)),
            change("B", |c| c.position = Some((960, 0))),
        ];
        assert!(plan(&two(), &changes).is_ok());
        let changes = [change("B", |c| c.position = Some((960, 0)))];
        assert!(plan(&two(), &changes).is_err());
        // Touching edges and gaps are fine, also above and below.
        let changes = [change("B", |c| c.position = Some((0, 1080)))];
        assert!(plan(&two(), &changes).is_ok());
        let changes = [change("B", |c| c.position = Some((-1920, 300)))];
        assert!(plan(&two(), &changes).is_ok());
    }

    #[test]
    fn a_mirror_may_lie_on_its_source() {
        let changes = [change("B", |c| {
            c.mirror = Some(Some("A".into()));
            c.position = Some((0, 0));
        })];
        let planned = plan(&two(), &changes).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(roles_of(&planned), vec![Role::Desktop, Role::Mirror(0)]);
    }

    #[test]
    fn roles_follow_the_wishes() {
        assert_eq!(
            roles(&[("A", true, None), ("B", true, None)]),
            vec![Role::Desktop, Role::Desktop]
        );
        assert_eq!(
            roles(&[
                ("A", true, None),
                ("B", false, None),
                ("C", true, Some("A"))
            ]),
            vec![Role::Desktop, Role::Off, Role::Mirror(0)]
        );
        // The source is off or gone: the mirror shows the desktop itself.
        assert_eq!(
            roles(&[("A", false, None), ("B", true, Some("A"))]),
            vec![Role::Off, Role::Desktop]
        );
        assert_eq!(roles(&[("B", true, Some("A"))]), vec![Role::Desktop]);
        // Nothing would be on: the first screen stays usable.
        assert_eq!(
            roles(&[("A", false, None), ("B", false, None)]),
            vec![Role::Desktop, Role::Off]
        );
        assert_eq!(roles(&[]), Vec::<Role>::new());
    }

    #[test]
    fn default_scales_by_density() {
        let cases = [
            // 24" Full HD, 27" 1440p: classic desktop density.
            ("DP-1", (1920, 1080), (531, 299), 1.0),
            ("DP-1", (2560, 1440), (597, 336), 1.0),
            // 14" Full HD, in a laptop and as a portable monitor.
            ("eDP-1", (1920, 1080), (309, 174), 1.0),
            ("HDMI-A-1", (1920, 1080), (309, 174), 1.25),
            // 27" 4K.
            ("DP-1", (3840, 2160), (597, 336), 1.5),
            // 13.3" 2560x1600 and 14" 2880x1800 laptops.
            ("eDP-1", (2560, 1600), (286, 179), 1.5),
            ("eDP-1", (2880, 1800), (302, 189), 1.75),
            // 15.6" 4K laptop.
            ("eDP-1", (3840, 2160), (344, 194), 2.0),
            // No size, or the aspect ratio instead of a size (TVs).
            ("HDMI-A-1", (1920, 1080), (0, 0), 1.0),
            ("HDMI-A-1", (3840, 2160), (16, 9), 1.0),
            // Small and dense, but too few pixels to scale up.
            ("DSI-1", (1024, 600), (154, 90), 1.0),
        ];
        for (name, (w, h), mm, want) in cases {
            assert_eq!(
                default_scale(name, mode(w, h, 60), mm),
                want,
                "{name} {w}x{h} on {mm:?}"
            );
        }
    }

    /// A 128 byte EDID with the given vendor bytes and descriptors.
    fn edid(descriptors: &[(u8, &str)], serial: u32) -> Vec<u8> {
        let mut e = vec![0u8; 128];
        e[..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
        // "DEL": D=4, E=5, L=12.
        let id: u16 = (4 << 10) | (5 << 5) | 12;
        e[8..10].copy_from_slice(&id.to_be_bytes());
        e[10..12].copy_from_slice(&0xA0C1u16.to_le_bytes());
        e[12..16].copy_from_slice(&serial.to_le_bytes());
        for (i, (tag, text)) in descriptors.iter().enumerate() {
            let at = 54 + i * 18;
            e[at + 3] = *tag;
            let mut field = [0x20u8; 13];
            let bytes = text.as_bytes();
            field[..bytes.len()].copy_from_slice(bytes);
            if bytes.len() < 13 {
                field[bytes.len()] = 0x0A;
            }
            e[at + 5..at + 18].copy_from_slice(&field);
        }
        // Unused descriptor slots hold a detailed timing (non-zero start).
        for i in descriptors.len()..4 {
            e[54 + i * 18] = 0x02;
            e[54 + i * 18 + 1] = 0x3A;
        }
        e
    }

    #[test]
    fn edid_names_the_screen() {
        let full = edid(&[(0xFC, "DELL U2720Q"), (0xFF, "7XK2T13")], 77);
        assert_eq!(
            parse_edid(&full),
            Some(("DEL".into(), "DELL U2720Q".into(), "7XK2T13".into()))
        );
        // No strings: product code and the numeric serial.
        assert_eq!(
            parse_edid(&edid(&[], 4711)),
            Some(("DEL".into(), "0xA0C1".into(), "4711".into()))
        );
        assert_eq!(
            parse_edid(&edid(&[(0xFC, "Thirteen chrs")], 0)),
            Some(("DEL".into(), "Thirteen chrs".into(), String::new()))
        );
        assert_eq!(parse_edid(&[]), None);
        assert_eq!(parse_edid(&[0u8; 128]), None);
        assert_eq!(parse_edid(&full[..100]), None);
        assert_eq!(screen_id("DEL", "A/B", ""), "DEL/A-B/");
    }
}
