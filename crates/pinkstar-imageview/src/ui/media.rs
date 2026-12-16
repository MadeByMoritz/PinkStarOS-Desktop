// SPDX-License-Identifier: LicenseRef-MOL-1.0
use super::{
    playback::{Control, Playback, Tracks, Update},
    Event, Viewer,
};
use pinkstar_i18n::{language, mark, tr, Language};
use pinkstar_kit::{
    geom::{Insets, Rect},
    layout::Flex,
    wayland::{video::VideoPlane, Repeat, Runtime, SourceId},
    widgets::{Button, ComboBox, Label, Slider},
    Action, ActionKind, App, WidgetId,
};
use std::{os::fd::BorrowedFd, time::Duration};
const RATES: [f64; 5] = [0.5, 0.75, 1., 1.5, 2.];
pub struct Controls {
    pub root: WidgetId,
    play: WidgetId,
    time: WidgetId,
    seek: WidgetId,
    volume: WidgetId,
    speed: WidgetId,
    audio: WidgetId,
    text: WidgetId,
    full: WidgetId,
    mute: WidgetId,
}
pub enum Input {
    Seek(f64),
    Volume(f64),
    Speed(usize),
    Audio(usize),
    Text(usize),
    Toggle,
    Mute,
    Full,
}
impl Controls {
    pub fn build(app: &mut App, col: WidgetId) -> Self {
        let gap = app.theme().metrics.spacing_small;
        let root = app.add_child(col, Flex::column().padding(Insets::all(gap)));
        let top = app.add_child(root, Flex::row().spacing(gap));
        let play = app.add_child(top, Button::tool("media-playback-pause"));
        let time = app.add_child(top, Label::new(""));
        let seek = app.add_child(top, Slider::new(0., 1000., 0.));
        app.update_props(seek, |p| p.flex = 1.);
        let full = app.add_child(top, Button::tool("view-fullscreen"));
        let bottom = app.add_child(root, Flex::row().spacing(gap));
        let mute = app.add_child(bottom, Button::tool("audio-volume-high"));
        let volume = app.add_child(bottom, Slider::new(0., 100., 100.));
        app.update_props(volume, |p| p.flex = 1.);
        let speed = app.add_child(bottom, ComboBox::new(&[""]).width(gap * 19.));
        let audio = app.add_child(bottom, ComboBox::new(&[""]).width(gap * 31.));
        let text = app.add_child(bottom, ComboBox::new(&[""]).width(gap * 34.));
        Self {
            root,
            play,
            time,
            seek,
            volume,
            speed,
            audio,
            text,
            full,
            mute,
        }
    }
    pub fn input(&self, a: &Action) -> Option<Input> {
        let id = a.source;
        Some(match a.kind {
            ActionKind::Clicked if id == self.play => Input::Toggle,
            ActionKind::Clicked if id == self.mute => Input::Mute,
            ActionKind::Clicked if id == self.full => Input::Full,
            ActionKind::ValueChanged(v) if id == self.seek => Input::Seek(v),
            ActionKind::ValueChanged(v) if id == self.volume => Input::Volume(v),
            ActionKind::Selected(Some(i)) if id == self.audio => Input::Audio(i),
            ActionKind::Selected(Some(i)) if id == self.text => Input::Text(i),
            ActionKind::Selected(Some(i)) if id == self.speed => Input::Speed(i),
            _ => return None,
        })
    }
    pub fn update(&self, app: &mut App, m: &Media) {
        let time = format!("{} / {}", clock(m.pos), clock(m.duration));
        app.with_widget::<Label, _>(self.time, |l, cx| l.set_text(cx, &time));
        for (id, v) in [
            (self.seek, 1000. * m.pos as f64 / m.duration.max(1) as f64),
            (self.volume, if m.muted { 0. } else { m.volume }),
        ] {
            app.with_widget::<Slider, _>(id, |s, cx| {
                if !s.is_dragging() {
                    s.set_value(cx, v)
                }
            });
        }
    }
    pub fn labels(&self, app: &mut App, m: &Media) {
        self.update(app, m);
        for (id, tip) in [
            (self.full, tr("Vollbild")),
            (self.mute, tr("Lautstärke")),
            (
                self.play,
                if m.paused {
                    tr("Abspielen")
                } else {
                    tr("Pause")
                },
            ),
            (self.volume, tr("Lautstärke")),
            (self.speed, tr("Geschwindigkeit")),
            (self.seek, tr("Position")),
            (self.audio, tr("Tonspur")),
            (self.text, tr("Untertitel")),
        ] {
            app.update_props(id, |p| p.tooltip = Some(tip.into()));
        }
        for (id, icon) in [
            (
                self.play,
                if m.paused {
                    "media-playback-start"
                } else {
                    "media-playback-pause"
                },
            ),
            (
                self.mute,
                if m.muted {
                    "audio-volume-muted"
                } else {
                    "audio-volume-high"
                },
            ),
        ] {
            app.with_widget::<Button, _>(id, |b, cx| b.set_icon(cx, icon));
        }
        let rates = RATES.map(|v| {
            let s = format!("{v}×");
            if language() == Language::German {
                s.replace('.', ",")
            } else {
                s
            }
        });
        let mut audio: Vec<_> = (1..=m.tracks.audio.len())
            .map(|i| format!("{} {i}", tr("Tonspur")))
            .collect();
        if audio.is_empty() {
            audio.push(tr("Tonspur").into())
        }
        let mut text = vec![format!("{} · {}", tr("Untertitel"), tr("Aus"))];
        text.extend((1..=m.tracks.text.len()).map(|i| format!("{} {i}", tr("Untertitel"))));
        for (id, items, i) in [
            (self.speed, rates.to_vec(), m.rate),
            (self.audio, audio, m.audio),
            (self.text, text, m.text),
        ] {
            app.update_props(id, |p| p.disabled = items.len() < 2);
            app.with_widget::<ComboBox, _>(id, |b, cx| {
                if b.items() != items || b.selection() != Some(i) {
                    b.set_items(cx, &items, Some(i))
                }
            });
        }
    }
}
fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

pub struct Media {
    player: Playback,
    plane: Option<VideoPlane>,
    size: Option<(u32, u32)>,
    pos: u64,
    duration: u64,
    tracks: Tracks,
    rate: usize,
    audio: usize,
    text: usize,
    volume: f64,
    muted: bool,
    pub paused: bool,
    ended: bool,
    pub hidden: bool,
    timer: Option<SourceId>,
    serial: u64,
}
impl Media {
    fn send(&self, c: Control) {
        let _ = self.player.tx.send(c);
    }
    fn seek(&mut self, ms: u64) {
        self.pos = ms.min(self.duration);
        self.ended = false;
        self.send(Control::Seek(self.pos, RATES[self.rate]))
    }
    fn input(&mut self, rt: &Runtime, input: Input) {
        match input {
            Input::Toggle => {
                if self.ended {
                    self.seek(0)
                }
                self.paused = !self.paused;
                self.send(Control::Pause(self.paused));
                if let Some(plane) = &mut self.plane {
                    plane.inhibit_idle(rt, !self.paused)
                }
            }
            Input::Seek(v) => self.seek((v * self.duration as f64 / 1000.) as u64),
            Input::Volume(v) => {
                self.muted = false;
                self.volume = v.clamp(0., 100.);
                self.send(Control::Volume(self.volume / 100.))
            }
            Input::Mute => {
                self.muted = !self.muted;
                self.send(Control::Volume(if self.muted {
                    0.
                } else {
                    self.volume / 100.
                }))
            }
            Input::Speed(i) if i < RATES.len() => {
                self.rate = i;
                self.seek(self.pos)
            }
            Input::Audio(_) | Input::Text(_) => {
                if let Input::Audio(i) = input {
                    self.audio = i
                }
                if let Input::Text(i) = input {
                    self.text = i
                }
                let mut ids = Vec::new();
                ids.extend(self.tracks.video.clone());
                ids.extend(self.tracks.audio.get(self.audio).cloned());
                if self.text > 0 {
                    ids.extend(self.tracks.text.get(self.text - 1).cloned())
                }
                self.send(Control::Select(ids));
            }
            _ => {}
        }
    }
    fn frame(&mut self, rt: &mut Runtime, rect: Rect) -> Option<()> {
        let sample = self.player.sample.lock().ok()?.take()?;
        let buf = sample.buffer()?;
        let info = gstreamer_video::VideoInfo::from_caps(sample.caps()?).ok()?;
        let (stride, offset) = if let Some(meta) = buf.meta::<gstreamer_video::VideoMeta>() {
            (*meta.stride().first()?, *meta.offset().first()?)
        } else {
            (*info.stride().first()?, *info.offset().first()?)
        };
        let size = (info.width(), info.height());
        let plane = self.plane.as_mut()?;
        plane.place(rect, size.0, size.1);
        if self.size.is_none() {
            plane.inhibit_idle(rt, !self.paused)
        }
        self.size = Some(size);
        let stride = u32::try_from(stride).ok()?;
        if buf.n_memory() == 1 && rt.supports_linear_video() {
            let mem = buf.peek_memory(0);
            if let Some(dma) = mem.downcast_memory_ref::<gstreamer_allocators::DmaBufMemory>() {
                // SAFETY: sample owns the GstMemory for this call and its clone is
                // held by the Wayland buffer until the compositor signals release.
                let fd = unsafe { BorrowedFd::borrow_raw(dma.fd()) };
                let off = u32::try_from(mem.offset().checked_add(offset)?).ok()?;
                if plane
                    .present_linear(rt, size, stride, off, fd, sample.clone())
                    .is_some()
                {
                    return Some(());
                }
            }
        }
        let map = buf.map_readable().ok()?;
        plane.present(rt, size, stride as usize, map.as_slice().get(offset..)?)
    }
}

impl Viewer {
    pub fn place_video(&mut self, rt: &mut Runtime) {
        if let Some(m) = &mut self.media {
            if let (Some(plane), Some(size), Some(rect)) = (
                &mut m.plane,
                m.size,
                rt.ui(self.win).and_then(|a| a.rect(self.widgets.content)),
            ) {
                plane.place(rect, size.0, size.1)
            }
        }
    }
    pub fn start_media(&mut self, rt: &mut Runtime, uri: String) {
        self.message = None;
        let Some(player) = Playback::start(
            uri,
            rt.supports_linear_video(),
            self.load_id,
            self.tx.clone(),
        ) else {
            self.media_error(rt);
            return;
        };
        self.media = Some(Media {
            player,
            plane: rt.video_plane(self.win),
            size: None,
            pos: 0,
            duration: 0,
            tracks: Tracks::default(),
            rate: 2,
            audio: 0,
            text: 0,
            volume: 100.,
            muted: false,
            paused: false,
            ended: false,
            hidden: false,
            timer: None,
            serial: 0,
        });
        self.activity(rt);
    }
    pub fn stop_media(&mut self, rt: &mut Runtime) {
        if let Some(mut m) = self.media.take() {
            if let Some(id) = m.timer.take() {
                rt.remove_source(id)
            }
            rt.hide_pointer(self.win, false)
        }
    }
    fn media_error(&mut self, rt: &mut Runtime) {
        self.stop_media(rt);
        self.message = Some(mark("Wiedergabe nicht möglich. Datei oder Codec prüfen."))
    }
    pub fn activity(&mut self, rt: &mut Runtime) {
        let Some(m) = &mut self.media else { return };
        if let Some(id) = m.timer.take() {
            rt.remove_source(id)
        }
        m.hidden = false;
        rt.hide_pointer(self.win, false);
        m.serial += 1;
        if self.full {
            let tx = self.tx.clone();
            let id = self.load_id;
            let serial = m.serial;
            m.timer = rt
                .add_timer(Duration::from_secs(2), move |_| {
                    tx.send(Event::Hide(id, serial));
                    Repeat::Stop
                })
                .ok();
        }
    }
    pub fn hide(&mut self, rt: &mut Runtime, serial: u64) {
        if let Some(m) = self
            .media
            .as_mut()
            .filter(|m| m.serial == serial && self.full)
        {
            m.hidden = true;
            m.timer = None;
            rt.hide_pointer(self.win, true);
        }
    }
    pub fn media_input(&mut self, rt: &mut Runtime, i: Input) {
        if matches!(i, Input::Full) {
            self.command(rt, "full")
        } else if let Some(m) = &mut self.media {
            m.input(rt, i);
            self.activity(rt)
        }
    }
    pub fn media_key(&mut self, rt: &mut Runtime, c: &str) -> bool {
        let Some(m) = &mut self.media else {
            return false;
        };
        match c {
            "play" => m.input(rt, Input::Toggle),
            "back" => m.seek(m.pos.saturating_sub(5000)),
            "forward" => m.seek(m.pos + 5000),
            "louder" => m.input(rt, Input::Volume(m.volume + 5.)),
            "quieter" => m.input(rt, Input::Volume(m.volume - 5.)),
            "mirror" => m.input(rt, Input::Mute),
            _ => return false,
        }
        self.activity(rt);
        true
    }
    pub fn media_update(&mut self, rt: &mut Runtime, u: Update) {
        let Some(m) = &mut self.media else { return };
        let rect = rt
            .ui(self.win)
            .and_then(|a| a.rect(self.widgets.content))
            .unwrap_or_default();
        match u {
            Update::Frame => {
                if m.frame(rt, rect).is_some() {
                    return;
                }
                self.media_error(rt)
            }
            Update::Progress(p, d) => {
                m.pos = p;
                m.duration = d;
                if let (Some(plane), Some(size)) = (&mut m.plane, m.size) {
                    plane.place(rect, size.0, size.1)
                }
                if let Some(app) = rt.ui(self.win) {
                    self.widgets.controls.update(app, m)
                }
                return;
            }
            Update::Tracks(t) => m.tracks = t,
            Update::Ended => {
                m.paused = true;
                m.ended = true;
                if let Some(p) = &mut m.plane {
                    p.inhibit_idle(rt, false)
                }
            }
            Update::Error => self.media_error(rt),
        }
        self.refresh(rt)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn time_display() {
        assert_eq!(super::clock(3_661_500), "01:01:01")
    }
}
