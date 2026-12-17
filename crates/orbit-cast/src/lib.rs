// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Wireless displays: the picture of a screen or a window, with its sound,
//! on a television or projector in the network that speaks Google Cast or
//! Miracast.
//!
//! - [`mdns`]: finding the displays.
//! - [`message`]: the envelope of the control connection (TLS, port 8009).
//! - [`control`]: starting the mirroring receiver and agreeing on streams.
//! - [`rtp`]: cutting encoded frames into encrypted packets, and reading
//!   what the receiver reports.
//! - [`sender`]: the UDP side: pacing, resending, clock reports.
//! - [`direct`]: a network with a display over Wi-Fi Direct.
//! - [`mice`] and [`wfd`]: Miracast: knocking at the display, and agreeing
//!   on the stream.

pub mod control;
pub mod direct;
pub mod mdns;
pub mod message;
pub mod mice;
pub mod rtp;
pub mod sender;
pub mod wfd;
