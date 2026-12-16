// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Wireless displays: the picture of a screen or a window, with its sound,
//! on a television or projector in the network that speaks Google Cast.
//!
//! - [`mdns`]: finding the displays.
//! - [`message`]: the envelope of the control connection (TLS, port 8009).
//! - [`control`]: starting the mirroring receiver and agreeing on streams.
//! - [`rtp`]: cutting encoded frames into encrypted packets, and reading
//!   what the receiver reports.
//! - [`sender`]: the UDP side: pacing, resending, clock reports.

pub mod control;
pub mod mdns;
pub mod message;
pub mod rtp;
pub mod sender;
