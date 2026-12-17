// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Blocking client for the IPC socket.

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use crate::{Event, Request, Response};

/// A connection to the compositor.
pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Client {
    pub fn connect(path: &Path) -> io::Result<Self> {
        let writer = UnixStream::connect(path)?;
        let reader = BufReader::new(writer.try_clone()?);
        Ok(Self { reader, writer })
    }

    fn read_line(&mut self) -> io::Result<String> {
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "compositor closed the connection",
            ));
        }
        Ok(line)
    }

    /// Send a request and wait for its response.
    pub fn request(&mut self, request: &Request) -> io::Result<Response> {
        let mut line = serde_json::to_string(request).map_err(io::Error::other)?;
        line.push('\n');
        self.writer.write_all(line.as_bytes())?;
        let answer = self.read_line()?;
        serde_json::from_str(&answer).map_err(io::Error::other)
    }

    /// Wait for the next event after a successful [`Request::Subscribe`].
    pub fn next_event(&mut self) -> io::Result<Event> {
        let line = self.read_line()?;
        serde_json::from_str(&line).map_err(io::Error::other)
    }
}
