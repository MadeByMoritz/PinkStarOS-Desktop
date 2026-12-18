// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Short sounds made here instead of shipped as files. The tools of
//! PipeWire play them.

use std::path::Path;
use std::process::{Command, Stdio};

pub const RATE: u32 = 48_000;

/// A note: pitch in Hertz, when it starts and how long it rings, in
/// seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    pub pitch: f64,
    pub start: f64,
    pub length: f64,
}

/// Samples of notes struck like a small bell: a soft start that fades
/// away, with a little of the octave above.
pub fn chime(notes: &[Note], loudness: f64) -> Vec<[i16; 2]> {
    let end = notes.iter().map(|n| n.start + n.length).fold(0.0, f64::max);
    let count = (end * f64::from(RATE)).ceil() as usize;
    (0..count)
        .map(|i| {
            let t = i as f64 / f64::from(RATE);
            let mut sum = 0.0;
            for n in notes {
                let at = t - n.start;
                if at < 0.0 || at >= n.length {
                    continue;
                }
                let turn = at * n.pitch * std::f64::consts::TAU;
                let fade = (1.0 - at / n.length).powi(3) * (at / 0.004).min(1.0);
                sum += (turn.sin() + 0.25 * (2.0 * turn).sin()) * fade;
            }
            let value = (sum * loudness).clamp(-1.0, 1.0);
            [(value * f64::from(i16::MAX)) as i16; 2]
        })
        .collect()
}

/// The sound as the contents of a stereo WAV file.
pub fn wave(frames: &[[i16; 2]]) -> Vec<u8> {
    let size = (frames.len() * 4) as u32;
    let mut out = Vec::with_capacity(size as usize + 44);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 4).to_le_bytes());
    out.extend(4u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(
        frames
            .iter()
            .flat_map(|[l, r]| [l.to_le_bytes(), r.to_le_bytes()])
            .flatten(),
    );
    out
}

/// Plays a sound file on the default device with a volume from 0 to 1;
/// blocks until it is over. Returns whether it was played.
pub fn play(file: &Path, volume: f64) -> bool {
    Command::new("pw-play")
        .arg(format!("--volume={:.3}", volume.clamp(0.0, 1.0)))
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Short system sounds shared by the shell and the settings preview.
pub fn cue(id: u32) -> Vec<Note> {
    let note = |pitch, start, length| Note {
        pitch,
        start,
        length,
    };
    match id {
        1 => vec![note(740.0, 0.0, 0.105)],
        2 => vec![note(523.25, 0.0, 0.16), note(784.0, 0.075, 0.22)],
        3 => vec![note(784.0, 0.0, 0.16), note(523.25, 0.075, 0.22)],
        4 => vec![note(987.77, 0.0, 0.24), note(1479.98, 0.04, 0.19)],
        5 => vec![note(392.0, 0.0, 0.23)],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_are_short_and_silence_is_explicit() {
        assert!(cue(0).is_empty());
        for id in 1..=5 {
            let samples = chime(&cue(id), 0.5);
            assert!(samples.len() < RATE as usize / 3);
            assert!(samples.iter().any(|s| s[0] != 0));
        }
    }

    #[test]
    fn a_chime_starts_and_ends_silent() {
        let note = Note {
            pitch: 880.0,
            start: 0.0,
            length: 0.2,
        };
        let frames = chime(&[note], 0.5);
        assert_eq!(frames.len(), 9600);
        assert_eq!(frames[0], [0, 0]);
        assert!(frames.iter().any(|f| f[0].abs() > 5000));
        assert!(frames[9590..].iter().all(|f| f[0].abs() < 10));
        let file = wave(&frames);
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(file.len(), 44 + frames.len() * 4);
    }
}
