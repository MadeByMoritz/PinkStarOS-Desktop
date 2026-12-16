// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Picture and sound: from PipeWire through the encoders to the network.

use std::sync::mpsc::Sender as Channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use pinkstar_cast::sender::{picture_limit, Encoded, Feedback};

use crate::speaker::{self, Speaker};

/// The size every display takes. Other shapes get black borders, so a
/// window may change its size while it is shown.
pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1080;
pub const RATE: u32 = 30;
pub const BIT_RATE: u32 = 8_000_000;
pub const SOUND_RATE: u32 = 128_000;

/// Name of the sound output; the panel knows it by this.
const OUTPUT: &str = "pinkstar-cast";

/// A still picture is sent this often, so a display that lost something has
/// the chance to ask for it.
const REPEAT_MS: u32 = 200;

/// Encoders by preference: the graphics card, then the processor.
const ENCODERS: [&str; 4] = ["vah264lpenc", "vah264enc", "openh264enc", "vp8enc"];

/// A running pipeline; dropping it ends it.
pub struct Media {
    /// Ends before the pipeline it feeds.
    speaker: Option<Speaker>,
    pipeline: gst::Pipeline,
}

impl Drop for Media {
    fn drop(&mut self) {
        self.speaker = None;
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// An encoder that is installed, and what the display calls its output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Encoder {
    element: &'static str,
    pub codec: &'static str,
}

/// The encoders of this computer, best first. `gst::init` has to be done.
pub fn encoders() -> Vec<Encoder> {
    ENCODERS
        .into_iter()
        .filter(|e| gst::ElementFactory::find(e).is_some())
        .map(|element| Encoder {
            element,
            codec: if element == "vp8enc" { "vp8" } else { "h264" },
        })
        .collect()
}

pub fn has_sound() -> bool {
    gst::ElementFactory::find("opusenc").is_some()
}

impl Encoder {
    /// The description of the encoder with settings for little delay: no
    /// frames that refer ahead, one picture back at most.
    fn describe(self) -> String {
        let kbit = BIT_RATE / 1000;
        match self.element {
            // Some graphics only offer constant quality in this mode.
            "vah264lpenc" | "vah264enc" => {
                let control = if self.offers_constant_rate() {
                    format!("rate-control=cbr bitrate={kbit}")
                } else {
                    "rate-control=cqp qpi=24 qpp=26".to_owned()
                };
                format!(
                    "{} name=encoder {control} b-frames=0 ref-frames=1 key-int-max=1024 target-usage=6",
                    self.element
                )
            }
            "openh264enc" => format!(
                "openh264enc name=encoder bitrate={BIT_RATE} rate-control=bitrate complexity=low gop-size=0 multi-thread=4 usage-type=screen"
            ),
            _ => format!(
                "vp8enc name=encoder deadline=1 cpu-used=8 threads=4 lag-in-frames=0 keyframe-max-dist=100000 error-resilient=default target-bitrate={BIT_RATE}"
            ),
        }
    }

    fn offers_constant_rate(self) -> bool {
        gst::ElementFactory::make(self.element)
            .build()
            .ok()
            .and_then(|e| e.find_property("rate-control"))
            .and_then(|p| {
                gst::glib::EnumClass::with_type(p.value_type())
                    .map(|c| c.value_by_nick("cbr").is_some())
            })
            .unwrap_or(false)
    }
}

fn parse(text: &str) -> Result<gst::Pipeline, String> {
    tracing::debug!(pipeline = text, "starting");
    gst::parse::launch(text)
        .map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "not a pipeline".to_owned())
}

/// Hands every encoded buffer to the network. The time of a frame is when
/// it came out of PipeWire, counted from `start`.
fn deliver(
    pipeline: &gst::Pipeline,
    stream: usize,
    start: Instant,
    out: Channel<Encoded>,
) -> Result<(), String> {
    let sink = pipeline
        .by_name("out")
        .and_then(|e| e.downcast::<AppSink>().ok())
        .ok_or("no output")?;
    let clocked = pipeline.downgrade();
    let mut last = Duration::ZERO;
    sink.set_callbacks(
        AppSinkCallbacks::builder()
            .new_sample(move |sink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                let data = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
                // How long ago the buffer was made.
                let age = clocked
                    .upgrade()
                    .and_then(|p| p.current_running_time())
                    .zip(buffer.pts())
                    .map_or(Duration::ZERO, |(now, made)| {
                        Duration::from_nanos(now.saturating_sub(made).nseconds())
                    });
                // Times have to rise, whatever the clocks do.
                let at = start
                    .elapsed()
                    .saturating_sub(age)
                    .max(last + Duration::from_millis(1));
                last = at;
                out.send(Encoded {
                    stream,
                    key: !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT),
                    at,
                    data: data.as_slice().to_vec(),
                })
                .map_err(|_| gst::FlowError::Eos)?;
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
    Ok(())
}

impl Media {
    /// Encodes the picture of a PipeWire node as stream `stream`.
    pub fn picture(
        node: u32,
        encoder: Encoder,
        stream: usize,
        start: Instant,
        out: Channel<Encoded>,
        feedback: &Arc<Feedback>,
    ) -> Result<Self, String> {
        let finish = if encoder.codec == "h264" {
            "h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au !"
        } else {
            ""
        };
        let pipeline = parse(&format!(
            "pipewiresrc path={node} do-timestamp=true keepalive-time={REPEAT_MS} always-copy=true ! \
             queue leaky=downstream max-size-buffers=2 max-size-bytes=0 max-size-time=0 ! \
             identity name=gate ! \
             videoconvertscale add-borders=true n-threads=4 ! \
             video/x-raw,format={},width={WIDTH},height={HEIGHT},pixel-aspect-ratio=1/1 ! \
             {} ! {finish} \
             appsink name=out sync=false max-buffers=8",
            if encoder.element.starts_with("va") { "NV12" } else { "I420" },
            encoder.describe()
        ))?;
        deliver(&pipeline, stream, start, out)?;
        let gate = pipeline
            .by_name("gate")
            .and_then(|g| g.static_pad("src"))
            .ok_or("no gate")?;
        let feedback = Arc::clone(feedback);
        let last: Mutex<Option<Instant>> = Mutex::new(None);
        let pause = Duration::from_micros(950_000 / u64::from(RATE));
        gate.add_probe(gst::PadProbeType::BUFFER, move |pad, _| {
            // Leaving out pictures before the encoder keeps the chain of
            // frames whole, when they come too fast for rate or network.
            let now = Instant::now();
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            let full = feedback.flying(stream) >= picture_limit(RATE);
            if full || last.is_some_and(|t| now.duration_since(t) < pause) {
                return gst::PadProbeReturn::Drop;
            }
            *last = Some(now);
            if feedback.take_key_wanted() {
                let event = gstreamer_video::DownstreamForceKeyUnitEvent::builder()
                    .all_headers(true)
                    .build();
                pad.push_event(event);
            }
            gst::PadProbeReturn::Ok
        });
        Self::run(pipeline)
    }

    /// Encodes sound as stream `stream`. The display appears as an output
    /// of this computer under its name; what plays there is sent.
    pub fn sound(
        name: &str,
        stream: usize,
        start: Instant,
        out: Channel<Encoded>,
    ) -> Result<Self, String> {
        let pipeline = parse(&format!(
            "appsrc name=sound is-live=true format=time block=false max-bytes=0 \
             caps=audio/x-raw,format=S16LE,rate={},channels={},layout=interleaved ! \
             opusenc bitrate={SOUND_RATE} frame-size=10 audio-type=generic ! \
             appsink name=out sync=false max-buffers=32",
            speaker::FREQUENCY,
            speaker::CHANNELS
        ))?;
        let input = pipeline
            .by_name("sound")
            .and_then(|e| e.downcast::<AppSrc>().ok())
            .ok_or("no input")?;
        deliver(&pipeline, stream, start, out)?;
        let mut me = Self::run(pipeline)?;
        let clocked = me.pipeline.downgrade();
        let length = gst::ClockTime::from_mseconds(speaker::PIECE.as_millis() as u64);
        let mut at = None;
        me.speaker = Some(Speaker::start(OUTPUT, name, move |data| {
            let Some(now) = clocked.upgrade().and_then(|p| p.current_running_time()) else {
                return false;
            };
            let time = at.unwrap_or(now);
            at = Some(time + length);
            let mut buffer = gst::Buffer::from_slice(data);
            if let Some(b) = buffer.get_mut() {
                b.set_pts(time);
                b.set_duration(length);
            }
            input.push_buffer(buffer).is_ok()
        })?);
        Ok(me)
    }

    fn run(pipeline: gst::Pipeline) -> Result<Self, String> {
        // One clock for all, the same the rest of the program reads.
        pipeline.use_clock(Some(&gst::SystemClock::obtain()));
        let me = Self {
            speaker: None,
            pipeline,
        };
        me.pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| me.error().unwrap_or_else(|| e.to_string()))?;
        Ok(me)
    }

    /// What went wrong, if something did.
    pub fn error(&self) -> Option<String> {
        let bus = self.pipeline.bus()?;
        while let Some(m) = bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos]) {
            match m.view() {
                gst::MessageView::Error(e) => {
                    return Some(format!("{}: {}", e.error(), e.debug().unwrap_or_default()))
                }
                gst::MessageView::Eos(_) => return Some("the picture ended".into()),
                _ => {}
            }
        }
        None
    }
}
