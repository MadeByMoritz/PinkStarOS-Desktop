// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Window management: connecting the layout model to Wayland windows,
//! focus, outputs and actions.

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use pinkstar_ipc::{Action, DesktopInfo, Event, OutputInfo, StateData, WindowInfo};
use smithay::desktop::{layer_map_for_output, Window, WindowSurfaceType};
use smithay::input::keyboard::XkbConfig;
use smithay::output::{Output, Scale};
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::wlr_layer::{KeyboardInteractivity, Layer};
use smithay::wayland::shell::xdg::{ToplevelSurface, XdgToplevelSurfaceData};
use tracing::{info, warn};

use crate::decoration::{client_rect, frame_size_for_client, Decoration};
use crate::layout::{Mode, Rect, Workspace};
use crate::render::comp_window_has_ssd;
use crate::state::{Comp, WinId, WinInfo};

fn title_of(toplevel: &ToplevelSurface) -> (String, String) {
    with_states(toplevel.wl_surface(), |states| {
        states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|d| d.lock().ok())
            .map(|a| {
                (
                    a.title.clone().unwrap_or_default(),
                    a.app_id.clone().unwrap_or_default(),
                )
            })
            .unwrap_or_default()
    })
}

impl Comp {
    pub fn window_for_surface(&self, surface: &WlSurface) -> Option<WinId> {
        self.windows.iter().find_map(|(id, info)| {
            info.window
                .toplevel()
                .is_some_and(|t| t.wl_surface() == surface)
                .then_some(*id)
        })
    }

    fn workspace(&mut self, output: &str) -> &mut Workspace<WinId> {
        self.workspaces.entry(output.to_owned()).or_default()
    }

    /// Windows shown on an output with their mode, bottom first.
    pub fn visible_placements(&self, output: &str) -> Vec<(WinId, Mode)> {
        let mut list: Vec<(WinId, Mode)> = Vec::new();
        let Some(ws) = self.workspaces.get(output) else {
            return list;
        };
        let Some(o) = self.output_by_name(output) else {
            return list;
        };
        let (Some(work), Some(out)) = (self.work_area(&o), self.output_rect(&o)) else {
            return list;
        };
        for p in ws.active().arrange(work, out, self.gap()) {
            list.push((p.window, p.mode));
        }
        list
    }

    /// Apply the layout of an output: configure sizes and states, map the
    /// visible windows into the space and update decorations.
    pub fn relayout(&mut self, output_name: &str) {
        let Some(output) = self.output_by_name(output_name) else {
            return;
        };
        let (Some(work), Some(out)) = (self.work_area(&output), self.output_rect(&output)) else {
            return;
        };
        let gap = self.gap();
        let scale = output.current_scale().fractional_scale();
        let placements = self.workspace(output_name).active().arrange(work, out, gap);
        let focused = self.focused;

        let hidden: Vec<WinId> = self
            .windows
            .iter()
            .filter(|(id, info)| {
                info.output == output_name && !placements.iter().any(|p| p.window == **id)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in hidden {
            if let Some(info) = self.windows.get_mut(&id) {
                info.frame = None;
                self.space.unmap_elem(&info.window);
            }
        }

        for p in placements {
            let Some(info) = self.windows.get_mut(&p.window) else {
                continue;
            };
            let Some(toplevel) = info.window.toplevel().cloned() else {
                continue;
            };
            let ssd = comp_window_has_ssd(&info.window) && p.mode != Mode::Fullscreen;
            let client = if ssd { client_rect(p.rect) } else { p.rect };
            let let_client_choose = info.float_from_client && p.mode == Mode::Floating;
            let active = focused == Some(p.window);
            toplevel.with_pending_state(|state| {
                state.size = if let_client_choose {
                    None
                } else {
                    Some((client.w.max(1), client.h.max(1)).into())
                };
                state.bounds = Some((work.w, work.h).into());
                let tiled = matches!(p.mode, Mode::Tiled | Mode::Maximized);
                for (flag, on) in [
                    (XdgState::Activated, active),
                    (XdgState::Fullscreen, p.mode == Mode::Fullscreen),
                    (XdgState::Maximized, p.mode == Mode::Maximized),
                    (XdgState::TiledLeft, tiled),
                    (XdgState::TiledRight, tiled),
                    (XdgState::TiledTop, tiled),
                    (XdgState::TiledBottom, tiled),
                ] {
                    if on {
                        state.states.set(flag);
                    } else {
                        state.states.unset(flag);
                    }
                }
            });
            if toplevel.is_initial_configure_sent() {
                toplevel.send_pending_configure();
            }
            info.frame = Some((p.rect, client, p.mode));
            if ssd {
                let icon_px =
                    (f64::from(crate::deco::theme::metrics::ICON_SIZE) * scale).round() as u32;
                let icon = self.icons.get(&info.app_id, icon_px);
                info.decoration.update(
                    &mut self.text,
                    p.rect,
                    scale,
                    crate::decoration::Caption {
                        title: &info.title,
                        icon,
                        active,
                        maximized: p.mode == Mode::Maximized,
                    },
                );
            }
            self.space
                .map_element(info.window.clone(), (client.x, client.y), false);
        }
        crate::backend::queue_redraw(self, &output);
    }

    pub fn relayout_all(&mut self) {
        for output in self.outputs() {
            self.relayout(&output.name());
        }
    }

    pub fn add_window(&mut self, toplevel: ToplevelSurface) {
        let id = self.next_window_id;
        self.next_window_id += 1;
        let (title, app_id) = title_of(&toplevel);
        let floating = toplevel.parent().is_some();
        let window = Window::new_wayland_window(toplevel);
        let output = self.current_output();
        let output_name = output.as_ref().map(|o| o.name()).unwrap_or_default();
        info!(id, app_id = %app_id, "new window");
        self.windows.insert(
            id,
            WinInfo {
                window,
                output: output_name.clone(),
                title,
                app_id,
                float_from_client: floating,
                mapped: false,
                frame: None,
                decoration: Decoration::default(),
            },
        );
        if let Some(output) = output {
            let work = self.work_area(&output).unwrap_or_default();
            let gap = self.gap();
            let float_rect = floating.then(|| work.centered(work.w / 2, work.h / 2));
            self.workspace(&output_name)
                .active_mut()
                .add(id, float_rect, work, gap);
        }
        self.ipc_broadcast(Event::WindowOpened { window: id });
        self.focus_window(Some(id));
    }

    pub fn remove_window(&mut self, id: WinId) {
        let Some(info) = self.windows.remove(&id) else {
            return;
        };
        self.space.unmap_elem(&info.window);
        if let Some(ws) = self.workspaces.get_mut(&info.output) {
            ws.remove(id);
        }
        info!(id, "window closed");
        self.ipc_broadcast(Event::WindowClosed { window: id });
        if self.focused == Some(id) {
            self.focused = None;
            self.refocus(&info.output);
        }
        self.relayout(&info.output);
    }

    /// Called on every commit of a toplevel's main surface.
    pub fn toplevel_committed(&mut self, id: WinId) {
        let Some(info) = self.windows.get_mut(&id) else {
            return;
        };
        let Some(toplevel) = info.window.toplevel().cloned() else {
            return;
        };
        if !toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
            return;
        }
        let has_buffer = smithay::backend::renderer::utils::with_renderer_surface_state(
            toplevel.wl_surface(),
            |s| s.buffer().is_some(),
        )
        .unwrap_or(false);
        if !info.mapped && has_buffer {
            info.mapped = true;
            if self.focused == Some(id) {
                self.apply_keyboard_focus();
            }
        }
        let Some(info) = self.windows.get_mut(&id) else {
            return;
        };
        if info.float_from_client {
            let geo = info.window.geometry();
            if geo.size.w > 0 && geo.size.h > 0 {
                info.float_from_client = false;
                let ssd = comp_window_has_ssd(&info.window);
                let (w, h) = if ssd {
                    frame_size_for_client(geo.size.w, geo.size.h)
                } else {
                    (geo.size.w, geo.size.h)
                };
                let output = info.output.clone();
                if let Some(o) = self.output_by_name(&output) {
                    let work = self.work_area(&o).unwrap_or_default();
                    let rect = work.centered(w, h);
                    if let Some(ws) = self.workspaces.get_mut(&output) {
                        if let Some(d) = ws.desktop_mut(ws.find(id).unwrap_or(ws.active_index())) {
                            d.set_floating_rect(id, rect);
                        }
                    }
                    self.relayout(&output);
                }
            }
        }
    }

    pub fn refresh_title(&mut self, id: WinId) {
        let Some(info) = self.windows.get_mut(&id) else {
            return;
        };
        let Some(toplevel) = info.window.toplevel() else {
            return;
        };
        let (title, app_id) = title_of(toplevel);
        if title != info.title || app_id != info.app_id {
            info.title = title;
            info.app_id = app_id;
            let output = info.output.clone();
            self.ipc_broadcast(Event::WindowChanged { window: id });
            self.relayout(&output);
        }
    }

    pub fn redraw_window(&mut self, id: WinId) {
        let visible = self
            .windows
            .get(&id)
            .filter(|i| i.frame.is_some())
            .map(|i| i.output.clone());
        if let Some(output) = visible.and_then(|n| self.output_by_name(&n)) {
            crate::backend::queue_redraw(self, &output);
        }
    }

    pub fn redraw_pointer_outputs(&mut self) {
        let pos = self.pointer_location();
        let outputs: Vec<Output> = self.space.output_under(pos).cloned().collect();
        for output in outputs {
            crate::backend::queue_redraw(self, &output);
        }
    }

    /// The layer surface that demands the keyboard, if any.
    fn exclusive_layer(&self) -> Option<WlSurface> {
        for output in self.space.outputs() {
            let map = layer_map_for_output(output);
            for layer_kind in [Layer::Overlay, Layer::Top] {
                for layer in map.layers_on(layer_kind) {
                    if layer.cached_state().keyboard_interactivity
                        == KeyboardInteractivity::Exclusive
                    {
                        return Some(layer.wl_surface().clone());
                    }
                }
            }
        }
        None
    }

    fn apply_keyboard_focus(&mut self) {
        let target = self.exclusive_layer().or_else(|| {
            self.focused
                .and_then(|id| self.windows.get(&id))
                .filter(|i| i.mapped)
                .and_then(|i| i.window.toplevel().map(|t| t.wl_surface().clone()))
        });
        if let Some(keyboard) = self.seat.get_keyboard() {
            if keyboard.current_focus() != target {
                keyboard.set_focus(self, target, SERIAL_COUNTER.next_serial());
            }
        }
    }

    pub fn update_layer_focus(&mut self) {
        self.apply_keyboard_focus();
    }

    /// Give a layer surface the keyboard after a click (on-demand focus).
    pub fn focus_layer_surface(&mut self, surface: &WlSurface) {
        let wants = self.space.outputs().any(|o| {
            layer_map_for_output(o)
                .layer_for_surface(surface, WindowSurfaceType::ALL)
                .is_some_and(|l| l.can_receive_keyboard_focus())
        });
        if wants {
            if let Some(keyboard) = self.seat.get_keyboard() {
                keyboard.set_focus(self, Some(surface.clone()), SERIAL_COUNTER.next_serial());
            }
        }
    }

    /// Focus a window (or nothing) and update activation and decorations.
    pub fn focus_window(&mut self, id: Option<WinId>) {
        let previous = self.focused;
        let mut outputs: Vec<String> = Vec::new();
        if let Some(prev) = previous.and_then(|p| self.windows.get(&p)) {
            outputs.push(prev.output.clone());
        }
        if let Some(id) = id {
            let Some(output) = self.windows.get(&id).map(|i| i.output.clone()) else {
                return;
            };
            if let Some(ws) = self.workspaces.get_mut(&output) {
                if let Some(index) = ws.find(id) {
                    if let Some(d) = ws.desktop_mut(index) {
                        d.set_focus(id);
                    }
                }
            }
            self.active_output = Some(output.clone());
            outputs.push(output);
        }
        self.focused = id;
        self.apply_keyboard_focus();
        outputs.dedup();
        for o in outputs {
            self.relayout(&o);
        }
        if previous != id {
            self.ipc_broadcast(Event::Focus { window: id });
        }
    }

    /// Focus whatever the active desktop of `output` considers focused.
    pub fn refocus(&mut self, output: &str) {
        let next = self
            .workspaces
            .get(output)
            .and_then(|ws| ws.active().focus());
        self.focus_window(next);
    }

    fn focused_context(&self) -> Option<(WinId, String, Rect, Rect)> {
        let id = self.focused?;
        let output_name = self.windows.get(&id)?.output.clone();
        let output = self.output_by_name(&output_name)?;
        Some((
            id,
            output_name,
            self.work_area(&output)?,
            self.output_rect(&output)?,
        ))
    }

    fn active_context(&self) -> Option<(String, Rect, Rect)> {
        let output = self.current_output()?;
        Some((
            output.name(),
            self.work_area(&output)?,
            self.output_rect(&output)?,
        ))
    }

    pub fn set_maximized(&mut self, id: WinId, on: bool) {
        let Some(output) = self.windows.get(&id).map(|i| i.output.clone()) else {
            return;
        };
        if let Some(ws) = self.workspaces.get_mut(&output) {
            if let Some(d) = ws.find(id).and_then(|i| ws.desktop_mut(i)) {
                d.set_maximized(id, on);
            }
        }
        self.relayout(&output);
    }

    pub fn set_fullscreen(&mut self, id: WinId, on: bool) {
        let Some(output) = self.windows.get(&id).map(|i| i.output.clone()) else {
            return;
        };
        if let Some(ws) = self.workspaces.get_mut(&output) {
            if let Some(d) = ws.find(id).and_then(|i| ws.desktop_mut(i)) {
                d.set_fullscreen(id, on);
            }
        }
        self.relayout(&output);
    }

    pub fn minimize(&mut self, id: WinId) {
        let Some(output) = self.windows.get(&id).map(|i| i.output.clone()) else {
            return;
        };
        if let Some(ws) = self.workspaces.get_mut(&output) {
            if let Some(d) = ws.find(id).and_then(|i| ws.desktop_mut(i)) {
                d.minimize(id);
            }
        }
        if self.focused == Some(id) {
            self.refocus(&output);
        }
        self.relayout(&output);
    }

    pub fn close_window(&mut self, id: WinId) {
        if let Some(t) = self.windows.get(&id).and_then(|i| i.window.toplevel()) {
            t.send_close();
        }
    }

    /// Run an action from a key binding or IPC.
    pub fn run_action(&mut self, action: &Action) -> Result<(), String> {
        let gap = self.gap();
        match action {
            Action::Spawn(args) => self.spawn(args),
            Action::Terminal => {
                let cmd = self.config.terminal.command.clone();
                self.spawn(&cmd)
            }
            Action::Close => {
                if let Some(id) = self.focused {
                    self.close_window(id);
                }
                Ok(())
            }
            Action::Fullscreen => {
                if let Some((id, output, ..)) = self.focused_context() {
                    let on = !self
                        .workspaces
                        .get(&output)
                        .is_some_and(|ws| ws.active().is_fullscreen(id));
                    self.set_fullscreen(id, on);
                }
                Ok(())
            }
            Action::Maximize => {
                if let Some((id, output, ..)) = self.focused_context() {
                    let on = !self
                        .workspaces
                        .get(&output)
                        .is_some_and(|ws| ws.active().is_maximized(id));
                    self.set_maximized(id, on);
                }
                Ok(())
            }
            Action::Minimize => {
                if let Some(id) = self.focused {
                    self.minimize(id);
                }
                Ok(())
            }
            Action::Unminimize => {
                if let Some((output, work, _)) = self.active_context() {
                    let restored = self
                        .workspace(&output)
                        .active_mut()
                        .unminimize_last(work, gap);
                    if let Some(id) = restored {
                        self.focus_window(Some(id));
                    }
                    self.relayout(&output);
                }
                Ok(())
            }
            Action::ToggleFloating => {
                if let Some((id, output, work, _)) = self.focused_context() {
                    self.workspace(&output)
                        .active_mut()
                        .toggle_floating(id, work, gap);
                    self.relayout(&output);
                }
                Ok(())
            }
            Action::Focus(dir) => {
                if let Some((output, work, out)) = self.active_context() {
                    let next = self
                        .workspace(&output)
                        .active_mut()
                        .focus_dir(*dir, work, out, gap);
                    if next.is_some() {
                        self.focus_window(next);
                    }
                }
                Ok(())
            }
            Action::Move(dir) => {
                if let Some((_, output, work, _)) = self.focused_context() {
                    self.workspace(&output)
                        .active_mut()
                        .move_dir(*dir, work, gap);
                    self.relayout(&output);
                }
                Ok(())
            }
            Action::Swap(dir) => {
                if let Some((_, output, work, _)) = self.focused_context() {
                    self.workspace(&output)
                        .active_mut()
                        .swap_dir(*dir, work, gap);
                    self.relayout(&output);
                }
                Ok(())
            }
            Action::Resize(dir) => {
                if let Some((_, output, ..)) = self.focused_context() {
                    self.workspace(&output).active_mut().resize_dir(*dir);
                    self.relayout(&output);
                }
                Ok(())
            }
            Action::Desktop(n) => {
                if let Some((output, ..)) = self.active_context() {
                    if self.workspace(&output).switch_to(usize::from(*n) - 1) {
                        self.refocus(&output);
                        self.relayout(&output);
                        self.ipc_broadcast(Event::Desktop {
                            output,
                            desktop: *n,
                        });
                    }
                }
                Ok(())
            }
            Action::MoveToDesktop(n) => {
                if let Some((id, output, work, _)) = self.focused_context() {
                    if self
                        .workspace(&output)
                        .move_to(id, usize::from(*n) - 1, work, gap)
                    {
                        self.refocus(&output);
                        self.relayout(&output);
                    }
                }
                Ok(())
            }
            Action::Vt(n) => crate::backend::change_vt(self, i32::from(*n)),
            Action::Screenshot => self.screenshot_to_pictures(),
            Action::Emit(name) => {
                self.ipc_broadcast(Event::Custom { name: name.clone() });
                Ok(())
            }
            Action::ReloadConfig => {
                self.reload_config();
                Ok(())
            }
            Action::Quit => {
                info!("quit requested");
                self.signal.stop();
                Ok(())
            }
        }
    }

    pub fn spawn(&mut self, args: &[String]) -> Result<(), String> {
        let Some((program, rest)) = args.split_first() else {
            return Err("empty command".into());
        };
        let mut command = Command::new(program);
        command
            .args(rest)
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env("XDG_SESSION_TYPE", "wayland")
            .env("XDG_CURRENT_DESKTOP", "PinkStarOS")
            .env_remove("DISPLAY")
            .env("XCURSOR_THEME", self.cursor.theme_name())
            .env("XCURSOR_SIZE", self.config.cursor.size.to_string())
            .stdin(Stdio::null())
            // A separate process group keeps signals aimed at the compositor
            // away from the programs it started.
            .process_group(0);
        if let Some(path) = crate::ipc::socket_path_string() {
            command.env(pinkstar_ipc::SOCKET_ENV, path);
        }
        match command.spawn() {
            Ok(mut child) => {
                info!(program = %program, pid = child.id(), "started");
                // Reap the child so it does not stay a zombie.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok(())
            }
            Err(e) => {
                warn!(program = %program, "cannot start: {e}");
                Err(format!("cannot start {program}: {e}"))
            }
        }
    }

    fn screenshot_to_pictures(&mut self) -> Result<(), String> {
        let dir = std::env::var_os("XDG_PICTURES_DIR")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Pictures"))
            })
            .ok_or("no picture directory")?
            .join("Screenshots");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        for output in self.outputs() {
            let path = dir.join(format!("pinkstar-{stamp}-{}.png", output.name()));
            crate::backend::screenshot(self, &output, &path)?;
            info!(path = %path.display(), "screenshot saved");
        }
        Ok(())
    }

    /// Put an output into the global space and give it its workspace.
    pub fn add_output(&mut self, output: &Output) {
        let name = output.name();
        let config = self.config.output(&name).cloned();
        let scale = config
            .as_ref()
            .map(|c| c.scale)
            .unwrap_or_else(|| output.current_scale().fractional_scale());
        let x = config.as_ref().and_then(|c| c.x).unwrap_or_else(|| {
            self.space
                .outputs()
                .filter_map(|o| self.space.output_geometry(o))
                .map(|g| g.loc.x + g.size.w)
                .max()
                .unwrap_or(0)
        });
        let y = config.as_ref().and_then(|c| c.y).unwrap_or(0);
        output.change_current_state(
            None,
            None,
            Some(Scale::Fractional(scale)),
            Some((x, y).into()),
        );
        self.space.map_output(output, (x, y));
        self.workspaces.entry(name.clone()).or_default();
        if self.active_output.is_none() {
            self.active_output = Some(name.clone());
            // Start with the pointer in the middle of the first output.
            if let Some(geo) = self.space.output_geometry(output) {
                self.pointer_pos = (geo.loc + geo.size.downscale(2).to_point()).to_f64();
            }
        }
        // Windows that opened while no output existed land here.
        let orphans: Vec<WinId> = self
            .windows
            .iter()
            .filter(|(_, i)| i.output.is_empty())
            .map(|(id, _)| *id)
            .collect();
        let work = self.work_area(output).unwrap_or_default();
        let gap = self.gap();
        for id in orphans {
            if let Some(info) = self.windows.get_mut(&id) {
                info.output = name.clone();
            }
            self.workspace(&name).active_mut().add(id, None, work, gap);
        }
        info!(output = %name, scale, x, y, "output added");
        self.ipc_broadcast(Event::OutputAdded {
            output: name.clone(),
        });
        self.relayout(&name);
        if self.focused.is_none() {
            self.refocus(&name);
        }
    }

    /// Take an output away; its windows move to the first remaining output.
    pub fn remove_output(&mut self, output: &Output) {
        let name = output.name();
        self.space.unmap_output(output);
        self.background.forget(&name);
        let target = self.space.outputs().next().cloned();
        if let Some(target) = target {
            let target_name = target.name();
            let work = self.work_area(&target).unwrap_or_default();
            let gap = self.gap();
            let moved = self
                .workspaces
                .get_mut(&name)
                .map(|ws| ws.drain())
                .unwrap_or_default();
            for (index, id, floating) in moved {
                if let Some(info) = self.windows.get_mut(&id) {
                    info.output = target_name.clone();
                }
                if let Some(d) = self.workspace(&target_name).desktop_mut(index) {
                    d.add(id, floating.map(|r| r.clamp_into(work)), work, gap);
                }
            }
            if self.active_output.as_deref() == Some(name.as_str()) {
                self.active_output = Some(target_name.clone());
            }
            self.relayout(&target_name);
            self.refocus(&target_name);
        }
        info!(output = %name, "output removed");
        self.ipc_broadcast(Event::OutputRemoved { output: name });
    }

    /// Re-read `compositor.toml` and apply everything that can change live.
    pub fn reload_config(&mut self) {
        let Some(path) = self.config_path.clone() else {
            return;
        };
        let (config, warnings) = crate::config::load(&path, false);
        for w in &warnings {
            warn!("config: {w}");
        }
        let input_changed = config.input != self.config.input;
        let cursor_changed = config.cursor != self.config.cursor;
        let background_changed = config.background != self.config.background;
        self.config = config;
        if input_changed {
            let input = self.config.input.clone();
            if let Some(keyboard) = self.seat.get_keyboard() {
                let xkb = XkbConfig {
                    rules: "",
                    model: &input.keyboard_model,
                    layout: &input.keyboard_layout,
                    variant: &input.keyboard_variant,
                    options: (!input.keyboard_options.is_empty())
                        .then(|| input.keyboard_options.clone()),
                };
                if let Err(e) = keyboard.set_xkb_config(self, xkb) {
                    warn!(
                        "keyboard layout '{}' rejected: {e:?}",
                        input.keyboard_layout
                    );
                }
                keyboard.change_repeat_info(input.repeat_rate, input.repeat_delay);
            }
            crate::backend::apply_input_config(self);
        }
        if cursor_changed {
            self.cursor = crate::cursor::CursorManager::new(&self.config.cursor);
        }
        if background_changed {
            self.background.reload(&self.config.background);
        }
        for output in self.outputs() {
            let Some(scale) = self.config.output(&output.name()).map(|c| c.scale) else {
                continue;
            };
            if output.current_scale().fractional_scale() != scale {
                output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
                layer_map_for_output(&output).arrange();
            }
        }
        self.relayout_all();
        info!(warnings = warnings.len(), "configuration reloaded");
        self.ipc_broadcast(Event::ConfigReloaded { warnings });
    }

    pub fn ipc_broadcast(&mut self, event: Event) {
        self.ipc.broadcast(&event);
    }

    /// Snapshot for `pinkstarctl state`.
    pub fn state_data(&self) -> StateData {
        let mut outputs = Vec::new();
        for output in self.space.outputs() {
            let name = output.name();
            let geo = self.space.output_geometry(output).unwrap_or_default();
            let ws = self.workspaces.get(&name);
            outputs.push(OutputInfo {
                name: name.clone(),
                x: geo.loc.x,
                y: geo.loc.y,
                width: geo.size.w,
                height: geo.size.h,
                scale: output.current_scale().fractional_scale(),
                refresh_mhz: output.current_mode().map(|m| m.refresh).unwrap_or(0),
                active_desktop: ws.map(|w| w.active_index() as u8 + 1).unwrap_or(1),
                desktops: ws
                    .map(|w| {
                        w.desktops()
                            .enumerate()
                            .map(|(i, d)| DesktopInfo {
                                index: i as u8 + 1,
                                windows: d.windows(),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            });
        }
        let mut windows: Vec<WindowInfo> = self
            .windows
            .iter()
            .map(|(id, info)| {
                let ws = self.workspaces.get(&info.output);
                let index = ws.and_then(|w| w.find(*id));
                let desktop = index.and_then(|i| ws.and_then(|w| w.desktop(i)));
                let (rect, mode) = info
                    .frame
                    .map(|(f, _, m)| (f, Some(m)))
                    .unwrap_or((Rect::default(), None));
                WindowInfo {
                    id: *id,
                    title: info.title.clone(),
                    app_id: info.app_id.clone(),
                    output: info.output.clone(),
                    desktop: index.map(|i| i as u8 + 1).unwrap_or(0),
                    x: rect.x,
                    y: rect.y,
                    width: rect.w,
                    height: rect.h,
                    floating: desktop.is_some_and(|d| d.is_floating(*id)),
                    fullscreen: mode == Some(Mode::Fullscreen),
                    maximized: mode == Some(Mode::Maximized),
                    minimized: desktop.is_some_and(|d| d.is_minimized(*id)),
                    focused: self.focused == Some(*id),
                    server_decorations: comp_window_has_ssd(&info.window),
                }
            })
            .collect();
        windows.sort_by_key(|w| w.id);
        StateData {
            outputs,
            windows,
            focused: self.focused,
        }
    }
}
