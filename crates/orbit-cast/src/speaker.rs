// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The display as a sound output of this computer. What plays there comes
//! out at an even pace, with silence while nothing plays: the display wants
//! sound without gaps, and nobody should wait for the first note.

use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::{StreamFlags, StreamState};
use spa::param::audio::{AudioFormat, AudioInfoRaw};
use spa::pod::Pod;

pub const FREQUENCY: u32 = 48_000;
pub const CHANNELS: u32 = 2;

/// One piece of sound, and how many bytes it has (16 bits a sample).
pub const PIECE: Duration = Duration::from_millis(10);
const PIECE_BYTES: usize = (FREQUENCY / 100 * CHANNELS * 2) as usize;

/// Sound waiting when playing starts, so that small delays are not heard.
const CUSHION: usize = 4 * PIECE_BYTES;
/// More than this is late; the oldest goes.
const LIMIT: usize = 12 * PIECE_BYTES;

/// PipeWire answers within this time or not at all.
const START: Duration = Duration::from_secs(3);

/// Evens out what comes in larger and smaller pieces.
#[derive(Default)]
struct Cushion {
    bytes: VecDeque<u8>,
    playing: bool,
}

impl Cushion {
    fn put(&mut self, data: &[u8]) {
        self.bytes.extend(data);
        if self.bytes.len() > LIMIT {
            let late = self.bytes.len() - CUSHION;
            // Whole samples of all channels, or left and right swap.
            self.bytes.drain(..late - late % 4);
        }
    }

    /// The next piece, silent if there is nothing to play.
    fn take(&mut self) -> Vec<u8> {
        self.playing = if self.playing {
            !self.bytes.is_empty()
        } else {
            self.bytes.len() >= CUSHION
        };
        let mut piece = Vec::with_capacity(PIECE_BYTES);
        if self.playing {
            let n = self.bytes.len().min(PIECE_BYTES);
            piece.extend(self.bytes.drain(..n));
        }
        piece.resize(PIECE_BYTES, 0);
        piece
    }
}

/// A running output; dropping it removes it.
pub struct Speaker {
    stop: pw::channel::Sender<()>,
    over: Arc<AtomicBool>,
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
        let _ = self.stop.send(());
    }
}

impl Speaker {
    /// Adds the output `name`, shown as `label`. `piece` gets the sound
    /// every [`PIECE`] until it returns false.
    pub fn start(
        name: &str,
        label: &str,
        mut piece: impl FnMut(Vec<u8>) -> bool + Send + 'static,
    ) -> Result<Self, String> {
        let cushion = Arc::new(Mutex::new(Cushion::default()));
        let over = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = pw::channel::channel();
        let (tell, told) = mpsc::channel();
        let (name, label) = (name.to_owned(), label.to_owned());
        let filled = Arc::clone(&cushion);
        std::thread::Builder::new()
            .name("cast-speaker".into())
            .spawn(move || {
                let failed = tell.clone();
                if let Err(e) = run(&name, &label, filled, stopped, &tell) {
                    tracing::warn!(error = %e, "sound output");
                    let _ = failed.send(Err(e));
                }
            })
            .map_err(|e| e.to_string())?;
        let me = Self {
            stop,
            over: Arc::clone(&over),
        };
        told.recv_timeout(START)
            .map_err(|_| "PipeWire did not answer".to_owned())??;
        std::thread::Builder::new()
            .name("cast-sound".into())
            .spawn(move || {
                let mut next = Instant::now();
                while !over.load(Ordering::Relaxed) {
                    next += PIECE;
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                    // Avoid sending a burst of overdue pieces on wakeup.
                    let now = Instant::now();
                    if now.saturating_duration_since(next) >= PIECE {
                        next = now;
                    }
                    let data = cushion
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .take();
                    if !piece(data) {
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(me)
    }
}

fn format() -> Option<Vec<u8>> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::S16LE);
    info.set_rate(FREQUENCY);
    info.set_channels(CHANNELS);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(position);
    let object = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(object),
    )
    .ok()
    .map(|(c, _)| c.into_inner())
}

fn run(
    name: &str,
    label: &str,
    cushion: Arc<Mutex<Cushion>>,
    stopped: pw::channel::Receiver<()>,
    tell: &mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let text = |e: pw::Error| e.to_string();
    pw::init();
    let main = pw::main_loop::MainLoopRc::new(None).map_err(text)?;
    let context = pw::context::ContextRc::new(&main, None).map_err(text)?;
    let core = context.connect_rc(None).map_err(text)?;
    let stream = pw::stream::StreamRc::new(
        core,
        name,
        properties! {
            *pw::keys::MEDIA_CLASS => "Audio/Sink",
            *pw::keys::NODE_NAME => name,
            *pw::keys::NODE_DESCRIPTION => label,
            *pw::keys::NODE_LATENCY => "480/48000",
            // Asleep it has no volume, which looks like silence everywhere.
            *pw::keys::NODE_ALWAYS_PROCESS => "true",
        },
    )
    .map_err(text)?;
    let _listener = stream
        .add_local_listener_with_user_data(())
        .state_changed({
            let (main, tell) = (main.downgrade(), tell.clone());
            move |_, (), _, new| {
                tracing::debug!(state = ?new, "sound output");
                match new {
                    // There for everyone, whether something plays or not.
                    StreamState::Paused => {
                        let _ = tell.send(Ok(()));
                    }
                    StreamState::Error(e) => {
                        let _ = tell.send(Err(e));
                        if let Some(main) = main.upgrade() {
                            main.quit();
                        }
                    }
                    _ => {}
                }
            }
        })
        .process(move |stream, ()| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let (from, size) = (data.chunk().offset() as usize, data.chunk().size() as usize);
            if let Some(sound) = data.data().and_then(|d| d.get(from..from + size)) {
                cushion
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .put(sound);
            }
        })
        .register()
        .map_err(text)?;
    let format = format().ok_or("no format")?;
    let mut formats: Vec<&Pod> = Pod::from_bytes(&format).into_iter().collect();
    stream
        .connect(
            spa::utils::Direction::Input,
            None,
            StreamFlags::MAP_BUFFERS,
            &mut formats,
        )
        .map_err(text)?;
    let _stop = stopped.attach(main.loop_(), {
        let main = Rc::new(main.downgrade());
        move |()| {
            if let Some(main) = main.upgrade() {
                main.quit();
            }
        }
    });
    main.run();
    let _ = stream.disconnect();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_fills_the_gaps() {
        let mut c = Cushion::default();
        assert_eq!(c.take(), vec![0; PIECE_BYTES]);
        // A little is not enough to start with.
        c.put(&vec![1; PIECE_BYTES]);
        assert_eq!(c.take(), vec![0; PIECE_BYTES]);
        c.put(&vec![1; CUSHION - PIECE_BYTES]);
        for _ in 0..CUSHION / PIECE_BYTES {
            assert_eq!(c.take(), vec![1; PIECE_BYTES]);
        }
        assert_eq!(c.take(), vec![0; PIECE_BYTES]);
    }

    #[test]
    fn late_sound_is_left_out() {
        let mut c = Cushion::default();
        c.put(&vec![1; LIMIT]);
        c.put(&[2; 6]);
        assert!(c.bytes.len() < CUSHION + 4);
        assert_eq!(c.bytes.back(), Some(&2));
    }
}
