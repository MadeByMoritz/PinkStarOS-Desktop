// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The sending side of the streams: a thread that puts frames on the
//! network, sends again what got lost, and tells the display the time.

use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender as Channel};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::control::{Stream, DELAY};
use crate::rtp::{self, Frame, Packetizer, Report};

/// The receiver needs to know what time it is before it can play anything,
/// and again whenever the clocks drift.
const CLOCK_REPORT: Duration = Duration::from_millis(500);
/// After this long without a word about frames on the way, the last packet
/// goes out again: the receiver may not know that there is anything.
const NUDGE: Duration = Duration::from_millis(150);
/// The same packet is not sent again sooner; the report that asks for it
/// may have left before the last copy arrived.
const RESEND_PAUSE: Duration = Duration::from_millis(30);
/// Packets in a row before the network gets to breathe.
const BURST: usize = 24;
const BREATH: Duration = Duration::from_micros(800);
/// How long the thread waits for a frame before it looks at the network.
const TICK: Duration = Duration::from_millis(3);

/// An encoded piece on its way to the thread.
pub struct Encoded {
    /// Number of the stream.
    pub stream: usize,
    pub key: bool,
    /// Since the start of the streams, see [`Sender::now`].
    pub at: Duration,
    pub data: Vec<u8>,
}

/// What the encoder has to know about the network.
#[derive(Default)]
pub struct Feedback {
    /// The next picture has to be a key frame.
    key_wanted: AtomicBool,
    /// Frames on the way by stream.
    flying: [AtomicU32; 2],
    sent: AtomicU64,
    resent: AtomicU64,
}

impl Feedback {
    /// Whether a key frame is wanted; asking once answers once.
    pub fn take_key_wanted(&self) -> bool {
        self.key_wanted.swap(false, Ordering::Relaxed)
    }

    /// Frames of a stream the receiver has not confirmed.
    pub fn flying(&self, stream: usize) -> u32 {
        self.flying
            .get(stream)
            .map_or(0, |f| f.load(Ordering::Relaxed))
    }

    /// Packets sent, and those of them sent again.
    pub fn packets(&self) -> (u64, u64) {
        (
            self.sent.load(Ordering::Relaxed),
            self.resent.load(Ordering::Relaxed),
        )
    }
}

struct Flying {
    created: Instant,
    id: u32,
    packets: Vec<(Vec<u8>, Instant)>,
}

struct Lane {
    ssrc: u32,
    clock: u32,
    video: bool,
    packetizer: Packetizer,
    next: u32,
    flying: VecDeque<Flying>,
    packets: u32,
    bytes: u32,
    heard: Instant,
}

/// The thread; dropping this ends it.
pub struct Sender {
    frames: Option<Channel<Encoded>>,
    feedback: Arc<Feedback>,
    start: Instant,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Sender {
    /// Sends `streams` to `to`. Frames name their stream by its place here.
    pub fn start(to: SocketAddr, streams: &[Stream]) -> io::Result<Self> {
        let any = if to.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
        let socket = UdpSocket::bind(any)?;
        socket.connect(to)?;
        socket.set_nonblocking(true)?;
        // Room for a whole key frame, so it does not wait for the radio.
        let _ = rustix::net::sockopt::set_socket_send_buffer_size(&socket, 2 << 20);
        let start = Instant::now();
        let lanes = streams
            .iter()
            .map(|s| Lane {
                ssrc: s.ssrc,
                clock: s.kind.clock(),
                video: matches!(s.kind, crate::control::Kind::Video { .. }),
                packetizer: Packetizer::new(s.ssrc, s.kind.payload_type(), s.secret),
                next: 0,
                flying: VecDeque::new(),
                packets: 0,
                bytes: 0,
                heard: start,
            })
            .collect();
        // Block the encoder callbacks instead of growing an unlimited backlog.
        // The raw sources have leaky queues before compression.
        let (tx, rx) = mpsc::sync_channel(12);
        let feedback = Arc::new(Feedback::default());
        let mut work = Work {
            socket,
            start,
            lanes,
            feedback: Arc::clone(&feedback),
            reported: None,
        };
        let thread = std::thread::Builder::new()
            .name("cast-network".into())
            .spawn(move || work.run(&rx))?;
        Ok(Self {
            frames: Some(tx),
            feedback,
            start,
            thread: Some(thread),
        })
    }

    /// The moment all times of frames count from.
    pub fn started(&self) -> Instant {
        self.start
    }

    /// For the encoder threads.
    pub fn input(&self) -> Option<Channel<Encoded>> {
        self.frames.clone()
    }

    pub fn feedback(&self) -> Arc<Feedback> {
        Arc::clone(&self.feedback)
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.frames = None;
        // Encoder threads may still hold copies of the channel; they end
        // with their pipeline, which belongs to the caller.
        if let Some(t) = self.thread.take() {
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }
}

struct Work {
    socket: UdpSocket,
    start: Instant,
    lanes: Vec<Lane>,
    feedback: Arc<Feedback>,
    reported: Option<Instant>,
}

// Keep a stalled receiver from closing the encoder gate permanently.
// A new key frame replaces the expired reference chain.
fn expire(frames: &mut VecDeque<Flying>, video: bool, now: Instant) -> bool {
    let expired = |f: &Flying| now.saturating_duration_since(f.created) >= DELAY;
    if video && frames.front().is_some_and(expired) {
        frames.clear();
        return true;
    }
    while frames.front().is_some_and(expired) || frames.len() > MAX_FLYING {
        frames.pop_front();
    }
    false
}

impl Work {
    fn run(&mut self, frames: &Receiver<Encoded>) {
        let mut video = VecDeque::new();
        loop {
            if video.is_empty() {
                match frames.recv_timeout(TICK) {
                    Ok(f) => self.schedule(f, &mut video),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            // Let audio pass queued pictures, preserving order within each stream.
            for f in frames.try_iter().take(12usize.saturating_sub(video.len())) {
                self.schedule(f, &mut video);
            }
            if let Some(frame) = video.pop_front() {
                self.frame(frame);
            }
            self.listen();
            let now = Instant::now();
            if self
                .reported
                .is_none_or(|t| now.duration_since(t) >= CLOCK_REPORT)
            {
                self.reported = Some(now);
                self.report_clock();
            }
            self.nudge(now);
        }
    }

    /// A full buffer or an unreachable port passes; what gets lost is sent
    /// again like anything else.
    fn send(socket: &UdpSocket, packet: &[u8]) {
        if let Err(e) = socket.send(packet) {
            if e.kind() == io::ErrorKind::WouldBlock {
                std::thread::sleep(BREATH);
                let _ = socket.send(packet);
            }
        }
    }

    fn schedule(&mut self, f: Encoded, video: &mut VecDeque<Encoded>) {
        if self.lanes.get(f.stream).is_some_and(|l| l.video) {
            video.push_back(f);
        } else if self.start.elapsed().saturating_sub(f.at) < DELAY {
            self.frame(f);
        }
    }

    fn frame(&mut self, f: Encoded) {
        // The clock has to be known before the first frame.
        if self.reported.is_none() {
            self.reported = Some(Instant::now());
            self.report_clock();
        }
        let Some(lane) = self.lanes.get_mut(f.stream) else {
            return;
        };
        let frame = Frame {
            id: lane.next,
            key: f.key,
            time: units(f.at, lane.clock),
            data: f.data,
        };
        lane.next = lane.next.wrapping_add(1);
        if lane.flying.is_empty() {
            lane.heard = Instant::now();
        }
        let mut out = Vec::new();
        for (i, p) in lane.packetizer.packets(&frame).into_iter().enumerate() {
            if i % BURST == BURST - 1 {
                std::thread::sleep(BREATH);
            }
            Self::send(&self.socket, &p);
            lane.packets = lane.packets.wrapping_add(1);
            lane.bytes = lane.bytes.wrapping_add(p.len() as u32);
            out.push((p, Instant::now()));
        }
        self.feedback
            .sent
            .fetch_add(out.len() as u64, Ordering::Relaxed);
        lane.flying.push_back(Flying {
            created: Instant::now(),
            id: frame.id,
            packets: out,
        });
        self.count(f.stream);
    }

    fn count(&self, stream: usize) {
        if let (Some(n), Some(lane)) = (self.feedback.flying.get(stream), self.lanes.get(stream)) {
            n.store(lane.flying.len() as u32, Ordering::Relaxed);
        }
    }

    fn listen(&mut self) {
        let mut buf = [0u8; 2048];
        // Give new audio a turn even during a flood of loss reports.
        for _ in 0..8 {
            let Ok(n) = self.socket.recv(&mut buf) else {
                break;
            };
            for r in rtp::reports(&buf[..n]) {
                self.report(r);
            }
        }
    }

    fn report(&mut self, r: Report) {
        let (Report::Progress { ssrc, .. } | Report::PictureLost { ssrc }) = r;
        let Some(i) = self.lanes.iter().position(|l| l.ssrc == ssrc) else {
            return;
        };
        let lane = &mut self.lanes[i];
        let Report::Progress {
            checkpoint, lost, ..
        } = r
        else {
            if lane.video {
                self.feedback.key_wanted.store(true, Ordering::Relaxed);
            }
            return;
        };
        let now = Instant::now();
        lane.heard = now;
        if let Some(latest) = lane.next.checked_sub(1) {
            let done = rtp::expand(checkpoint, latest);
            while lane
                .flying
                .front()
                .is_some_and(|f| f.id <= done && done <= latest)
            {
                lane.flying.pop_front();
            }
        }
        let mut again = 0;
        'repair: for (frame, packet) in lost {
            let Some(f) = lane.flying.iter_mut().find(|f| f.id as u8 == frame) else {
                continue;
            };
            if now.saturating_duration_since(f.created) + RESEND_PAUSE >= DELAY {
                continue;
            }
            for (n, (data, sent)) in f.packets.iter_mut().enumerate() {
                let wanted = packet.is_none_or(|p| usize::from(p) == n);
                if wanted && now.duration_since(*sent) >= RESEND_PAUSE {
                    lane.packetizer.renumber(data);
                    Self::send(&self.socket, data);
                    *sent = now;
                    again += 1;
                    if again >= BURST as u64 {
                        break 'repair;
                    }
                }
            }
        }
        self.feedback.sent.fetch_add(again, Ordering::Relaxed);
        self.feedback.resent.fetch_add(again, Ordering::Relaxed);
        self.count(i);
    }

    fn report_clock(&mut self) {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let running = self.start.elapsed();
        for lane in &self.lanes {
            let p = rtp::sender_report(
                lane.ssrc,
                rtp::ntp(wall),
                units(running, lane.clock),
                lane.packets,
                lane.bytes,
            );
            Self::send(&self.socket, &p);
        }
    }

    fn nudge(&mut self, now: Instant) {
        for (i, lane) in self.lanes.iter_mut().enumerate() {
            if expire(&mut lane.flying, lane.video, now) {
                self.feedback.key_wanted.store(true, Ordering::Relaxed);
            }
            if let Some(count) = self.feedback.flying.get(i) {
                count.store(lane.flying.len() as u32, Ordering::Relaxed);
            }
            let Some((data, sent)) = lane.flying.back_mut().and_then(|f| f.packets.last_mut())
            else {
                continue;
            };
            if now.duration_since(*sent) > NUDGE && now.duration_since(lane.heard) > NUDGE {
                lane.packetizer.renumber(data);
                Self::send(&self.socket, data);
                *sent = now;
            }
        }
    }
}

/// More than the 8 bits of the reports can tell apart makes no sense.
const MAX_FLYING: usize = 120;

/// Pictures on the way after which the encoder should leave some out: as
/// many as fit into the time the display waits.
pub fn picture_limit(rate: u32) -> u32 {
    (DELAY.as_millis() as u32 * rate / 1000).max(4)
}

fn units(t: Duration, clock: u32) -> u32 {
    (t.as_nanos() * u128::from(clock) / 1_000_000_000) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_video_recovers_and_recent_audio_survives() {
        let start = Instant::now();
        for video in [true, false] {
            let mut queue: VecDeque<_> = (0..12)
                .map(|id| Flying {
                    id,
                    created: start + Duration::from_millis(u64::from(id) * 10),
                    packets: vec![],
                })
                .collect();
            assert!(!expire(
                &mut queue,
                video,
                start + DELAY - Duration::from_millis(1)
            ));
            assert_eq!(expire(&mut queue, video, start + DELAY), video);
            assert_eq!(queue.len(), if video { 0 } else { 11 });
            assert!(!expire(&mut queue, video, start + DELAY));
        }
    }

    #[test]
    fn times_turn_into_units_and_wrap() {
        assert_eq!(units(Duration::from_millis(1500), 90_000), 135_000);
        // After 13 hours the number starts over, as RTP wants it.
        let long = Duration::from_secs(50_000);
        assert_eq!(units(long, 90_000), (4_500_000_000u64 % (1 << 32)) as u32);
        assert_eq!(picture_limit(30), 12);
    }
}
