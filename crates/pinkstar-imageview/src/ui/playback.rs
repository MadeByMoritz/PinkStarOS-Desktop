// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! All state changes, queries and shutdown of playbin run off the UI thread.
use super::Event;
use gstreamer::{self as gst, prelude::*, ClockTime, State};
use gstreamer_app::{AppSink, AppSinkCallbacks};
use pinkstar_kit::wayland::Sender;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub struct Tracks {
    pub video: Option<String>,
    pub audio: Vec<String>,
    pub text: Vec<String>,
}
pub enum Update {
    Frame,
    Progress(u64, u64),
    Tracks(Tracks),
    Ended,
    Error,
}
pub enum Control {
    Pause(bool),
    Seek(u64, f64),
    Volume(f64),
    Select(Vec<String>),
    Stop,
    Message(gst::Message),
}
pub type Latest = Arc<Mutex<Option<gst::Sample>>>;

pub struct Playback {
    pub tx: mpsc::Sender<Control>,
    pub sample: Latest,
}
impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.tx.send(Control::Stop);
    }
}

impl Playback {
    pub fn start(uri: String, linear: bool, id: u64, output: Sender<Event>) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let shared = Self {
            tx: tx.clone(),
            sample: Default::default(),
        };
        let latest = shared.sample.clone();
        std::thread::Builder::new()
            .name("playbin".into())
            .spawn(move || {
                let notify = move |update| {
                    output.send(Event::Media(id, update));
                };
                let send = notify.clone();
                let push = move |sample: gst::Sample| {
                    let mut last = latest.lock().map_err(|_| gst::FlowError::Error)?;
                    if last.replace(sample).is_none() {
                        send(Update::Frame)
                    }
                    Ok(gst::FlowSuccess::Ok)
                };
                let preroll = push.clone();
                let callbacks = AppSinkCallbacks::builder()
                    .new_sample(move |s| push(s.pull_sample().map_err(|_| gst::FlowError::Eos)?))
                    .new_preroll(move |s| {
                        preroll(s.pull_preroll().map_err(|_| gst::FlowError::Eos)?)
                    })
                    .build();
                if run(uri, linear, callbacks, tx, rx, &notify).is_err() {
                    notify(Update::Error)
                }
            })
            .ok()?;
        Some(shared)
    }
}

struct Pipeline(gst::Element);
impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.0.set_state(State::Null);
    }
}

fn run(
    uri: String,
    linear: bool,
    callbacks: AppSinkCallbacks,
    tx: mpsc::Sender<Control>,
    rx: mpsc::Receiver<Control>,
    notify: &impl Fn(Update),
) -> Result<(), ()> {
    gst::init().map_err(|_| ())?;
    let caps = if linear {
        "video/x-raw(memory:DMABuf),format=BGRx;video/x-raw,format=BGRx"
    } else {
        "video/x-raw,format=BGRx"
    };
    let caps = caps.parse::<gst::Caps>().map_err(|_| ())?;
    let sink = AppSink::builder()
        .sync(true)
        .max_buffers(2)
        .drop(true)
        .caps(&caps)
        .callbacks(callbacks)
        .build();
    let audio = gst::ElementFactory::make("pipewiresink")
        .build()
        .or_else(|_| gst::ElementFactory::make("autoaudiosink").build())
        .map_err(|_| ())?;
    let pipeline = Pipeline(
        gst::ElementFactory::make("playbin3")
            .property("uri", &uri)
            .property("video-sink", &sink)
            .property("audio-sink", &audio)
            .build()
            .map_err(|_| ())?,
    );
    let p = &pipeline.0;
    let bus = p.bus().ok_or(())?;
    bus.set_sync_handler(move |_, m| {
        if matches!(
            m.view(),
            gst::MessageView::Error(_)
                | gst::MessageView::Eos(_)
                | gst::MessageView::StreamCollection(_)
                | gst::MessageView::AsyncDone(_)
        ) {
            let _ = tx.send(Control::Message(m.clone()));
        }
        gst::BusSyncReply::Drop
    });
    let mut paused = false;
    p.set_state(State::Playing).map_err(|_| ())?;
    loop {
        let command = if paused {
            rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(Duration::from_millis(250))
        };
        match command {
            Ok(Control::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Control::Pause(stop)) => {
                paused = stop;
                p.set_state(if paused {
                    State::Paused
                } else {
                    State::Playing
                })
                .map_err(|_| ())?;
            }
            Ok(Control::Seek(ms, rate)) => {
                let _ = p.seek(
                    rate,
                    gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
                    gst::SeekType::Set,
                    ClockTime::from_mseconds(ms),
                    gst::SeekType::None,
                    ClockTime::NONE,
                );
            }
            Ok(Control::Volume(v)) => p.set_property("volume", v),
            Ok(Control::Select(ids)) => {
                if !ids.is_empty() {
                    p.send_event(gst::event::SelectStreams::new(
                        ids.iter().map(String::as_str),
                    ));
                }
            }
            Ok(Control::Message(m)) => match m.view() {
                gst::MessageView::Error(e) => {
                    tracing::warn!("playback failed: {}", e.error());
                    return Err(());
                }
                gst::MessageView::Eos(_) => {
                    paused = true;
                    let _ = p.set_state(State::Paused);
                    notify(Update::Ended)
                }
                gst::MessageView::StreamCollection(s) => {
                    let mut tracks = Tracks::default();
                    for stream in s.stream_collection().iter() {
                        let Some(id) = stream.stream_id().map(|s| s.to_string()) else {
                            continue;
                        };
                        let kind = stream.stream_type();
                        if kind.contains(gst::StreamType::VIDEO) {
                            tracks.video.get_or_insert(id);
                        } else if kind.contains(gst::StreamType::AUDIO) {
                            tracks.audio.push(id)
                        } else if kind.contains(gst::StreamType::TEXT) {
                            tracks.text.push(id)
                        }
                    }
                    notify(Update::Tracks(tracks))
                }
                _ => {}
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let query = |time: Option<ClockTime>| time.map_or(0, |t| t.mseconds());
        notify(Update::Progress(
            query(p.query_position()),
            query(p.query_duration()),
        ));
    }
    Ok(())
}
