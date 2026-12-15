// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Output and input device, their volume, and the volume per application.

use pinkstar_i18n::tr;
use pinkstar_kit::widgets::{CheckBox, ComboBox, Label, LabelStyle, Slider};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_system::audio::{AudioDevice, AudioState, Direction};

use super::{ellipsize, min_width, set_choice, set_disabled, set_text, Ctx, Page};
use crate::model::format;
use crate::ui::form::Builder;

const VOLUME_STEP: f64 = 0.01;
/// Volumes this close count as equal: the sound server rounds what it gets,
/// and a slider under the pointer must not jump back by a hair.
const VOLUME_TOLERANCE: f64 = 0.005;
const SLIDER_WIDTH: f32 = 240.0;
/// Room for "100 %", so the mute box does not move while dragging.
const PERCENT_WIDTH: f32 = 40.0;
const DEVICE_WIDTH: f32 = 280.0;
/// Characters of an application name that fit the label column.
const NAME_CHARS: usize = 24;

/// The widgets of one volume line.
#[derive(Debug, Clone, Copy)]
struct Volume {
    slider: WidgetId,
    percent: WidgetId,
    mute: WidgetId,
}

impl Volume {
    fn build(b: &mut Builder<'_>, parent: WidgetId, volume: f64, muted: bool) -> Volume {
        let line = b.line(parent);
        let slider = b.add(
            line,
            Slider::new(0.0, 1.0, volume.clamp(0.0, 1.0)).step(VOLUME_STEP),
        );
        min_width(b.app, slider, SLIDER_WIDTH);
        let percent = b.add(
            line,
            Label::new(&format::percent(volume)).style(LabelStyle::Dim),
        );
        min_width(b.app, percent, PERCENT_WIDTH);
        let mute = b.add(line, CheckBox::new(tr("Stumm")).checked(muted));
        Volume {
            slider,
            percent,
            mute,
        }
    }

    fn show(&self, app: &mut App, volume: f64, muted: bool) {
        let v = volume.clamp(0.0, 1.0);
        app.with_widget::<Slider, _>(self.slider, |w, cx| {
            if (w.value() - v).abs() > VOLUME_TOLERANCE {
                w.set_value(cx, v);
            }
        });
        set_text(app, self.percent, &format::percent(volume));
        app.with_widget::<CheckBox, _>(self.mute, |w, cx| {
            if w.is_checked() != muted {
                w.set_checked(cx, muted);
            }
        });
    }
}

/// What decides the widgets of the page; volumes and mute states are
/// updated in place, anything else builds the page again.
#[derive(Debug, Default, PartialEq)]
struct Shape {
    available: bool,
    sinks: Vec<(String, String)>,
    sources: Vec<(String, String)>,
    default_sink: Option<String>,
    default_source: Option<String>,
    streams: Vec<(u32, String, bool)>,
}

fn shape(a: &AudioState) -> Shape {
    let devices = |list: &[AudioDevice]| {
        list.iter()
            .map(|d| (d.name.clone(), d.description.clone()))
            .collect()
    };
    Shape {
        available: a.available.is_available(),
        sinks: devices(&a.sinks),
        sources: devices(&a.sources),
        default_sink: a.output().map(|d| d.name.clone()),
        default_source: a.input().map(|d| d.name.clone()),
        streams: a
            .playback
            .iter()
            .map(|s| (s.index, s.app_name.clone(), s.volume_writable))
            .collect(),
    }
}

/// One device side: the choice of device and the volume of the chosen one.
#[derive(Debug, Default, Clone, Copy)]
struct Side {
    combo: Option<WidgetId>,
    volume: Option<Volume>,
    /// Server index of the device the volume line belongs to.
    device: Option<u32>,
}

#[derive(Default)]
pub struct Sound {
    shape: Shape,
    output: Side,
    input: Side,
    /// Playback streams by server index.
    streams: Vec<(u32, Volume)>,
}

/// Device choice and volume rows of one direction.
fn build_side(
    b: &mut Builder<'_>,
    section: WidgetId,
    keys: (&'static str, &'static str),
    devices: &[AudioDevice],
    empty: &str,
) -> Side {
    let row = b.row(section, keys.0);
    if devices.is_empty() {
        b.hint(row, empty);
        return Side::default();
    }
    let names: Vec<&str> = devices.iter().map(|d| d.description.as_str()).collect();
    let current = devices.iter().position(|d| d.is_default);
    let combo = b.add(
        row,
        ComboBox::new(&names)
            .selected(current.unwrap_or(0))
            .width(DEVICE_WIDTH),
    );
    let mut side = Side {
        combo: Some(combo),
        ..Side::default()
    };
    if let Some(d) = current.and_then(|i| devices.get(i)) {
        let row = b.row(section, keys.1);
        side.volume = Some(Volume::build(b, row, d.volume, d.muted));
        side.device = Some(d.index);
    }
    side
}

impl Page for Sound {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let a = &cx.backend.snap.audio;
        *self = Sound {
            shape: shape(a),
            ..Sound::default()
        };
        if !a.available.is_available() {
            let s = b.section(page, tr("Ton"));
            b.hint(
                s,
                tr("Kein Tondienst erreichbar. Ohne PipeWire oder PulseAudio lässt sich hier nichts einstellen."),
            );
            return;
        }
        let s = b.section(page, tr("Ausgabe"));
        self.output = build_side(
            b,
            s,
            ("sound.output", "sound.output_volume"),
            &a.sinks,
            tr("Kein Ausgabegerät gefunden."),
        );
        let s = b.section(page, tr("Eingabe"));
        self.input = build_side(
            b,
            s,
            ("sound.input", "sound.input_volume"),
            &a.sources,
            tr("Kein Eingabegerät gefunden."),
        );

        let s = b.section(page, tr("Wiedergabe"));
        if a.playback.is_empty() {
            let row = b.row(s, "sound.streams");
            b.hint(row, tr("Gerade gibt kein Programm Ton wieder."));
            return;
        }
        for (i, stream) in a.playback.iter().enumerate() {
            let name = if stream.app_name.is_empty() {
                &stream.media_name
            } else {
                &stream.app_name
            };
            let (row, content) = b.row_with(s, &ellipsize(name, NAME_CHARS));
            if i == 0 {
                b.mark("sound.streams", row);
            }
            let v = Volume::build(b, content, stream.volume, stream.muted);
            if !stream.volume_writable {
                set_disabled(b.app, v.slider, true);
            }
            if !stream.media_name.is_empty() && stream.media_name != *name {
                b.add(
                    content,
                    Label::new(&ellipsize(&stream.media_name, 48)).style(LabelStyle::Dim),
                );
            }
            self.streams.push((stream.index, v));
        }
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = a.source;
        for (dir, side) in [
            (Direction::Output, self.output),
            (Direction::Input, self.input),
        ] {
            let devices = match dir {
                Direction::Output => &cx.backend.snap.audio.sinks,
                Direction::Input => &cx.backend.snap.audio.sources,
            };
            match &a.kind {
                ActionKind::Selected(Some(i)) if side.combo == Some(src) => {
                    if let Some(name) = devices.get(*i).map(|d| d.name.clone()) {
                        let now = cx.backend.set_default_device(dir, &name);
                        cx.changed(now);
                    }
                    return true;
                }
                ActionKind::ValueChanged(v) if side.volume.map(|v| v.slider) == Some(src) => {
                    if let (Some(index), Some(vol)) = (side.device, side.volume) {
                        set_text(app, vol.percent, &format::percent(*v));
                        let now = cx.backend.set_volume(dir, index, *v);
                        cx.changed(now);
                    }
                    return true;
                }
                ActionKind::Toggled(on) if side.volume.map(|v| v.mute) == Some(src) => {
                    if let Some(index) = side.device {
                        let now = cx.backend.set_mute(dir, index, *on);
                        cx.changed(now);
                    }
                    return true;
                }
                _ => {}
            }
        }
        for &(index, vol) in &self.streams {
            match &a.kind {
                ActionKind::ValueChanged(v) if vol.slider == src => {
                    set_text(app, vol.percent, &format::percent(*v));
                    let now = cx.backend.set_stream_volume(index, *v);
                    cx.changed(now);
                    return true;
                }
                ActionKind::Toggled(on) if vol.mute == src => {
                    let now = cx.backend.set_stream_mute(index, *on);
                    cx.changed(now);
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    fn refresh(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let a = &cx.backend.snap.audio;
        if shape(a) != self.shape {
            cx.out.rebuild = true;
            return;
        }
        for (side, device, list) in [
            (self.output, a.output(), &a.sinks),
            (self.input, a.input(), &a.sources),
        ] {
            if let (Some(v), Some(d)) = (side.volume, device) {
                v.show(app, d.volume, d.muted);
            }
            if let Some(combo) = side.combo {
                set_choice(app, combo, list.iter().position(|d| d.is_default));
            }
        }
        for &(index, v) in &self.streams {
            if let Some(s) = a.playback.iter().find(|s| s.index == index) {
                v.show(app, s.volume, s.muted);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::demo;

    #[test]
    fn volume_changes_keep_the_shape() {
        let mut a = demo::snapshot().audio;
        let before = shape(&a);
        a.sinks[0].volume = 0.1;
        a.playback[0].muted = true;
        assert_eq!(shape(&a), before);
    }

    #[test]
    fn new_streams_and_defaults_change_the_shape() {
        let mut a = demo::snapshot().audio;
        let before = shape(&a);
        a.playback.pop();
        assert_ne!(shape(&a), before);
        let mut a = demo::snapshot().audio;
        demo::set_default(&mut a, Direction::Output, "headphones");
        assert_ne!(shape(&a), before);
    }
}
