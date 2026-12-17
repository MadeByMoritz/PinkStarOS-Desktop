// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Network throughput from `/proc/net/dev`.

use crate::parse::{fields, lines, u64_of};

/// Throughput of one network interface between two samples.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetInterface {
    /// Interface name (`wlp2s0`, `enp3s0`, `lo`).
    pub name: String,
    /// Bytes received per second.
    pub rx_per_sec: f64,
    /// Bytes sent per second.
    pub tx_per_sec: f64,
    /// Bytes received since the interface came up.
    pub rx_total: u64,
    /// Bytes sent since the interface came up.
    pub tx_total: u64,
    /// The loopback interface; a UI usually leaves it out of totals.
    pub loopback: bool,
}

/// Parses `/proc/net/dev` into `(name, rx_bytes, tx_bytes)`.
pub(crate) fn parse_net_dev(buf: &[u8]) -> impl Iterator<Item = (&str, u64, u64)> {
    lines(buf).filter_map(|line| {
        let colon = line.iter().position(|&b| b == b':')?;
        let name = std::str::from_utf8(crate::parse::trim(&line[..colon])).ok()?;
        let mut cols = fields(&line[colon + 1..]);
        let rx = cols.next().and_then(u64_of)?;
        // Seven more receive columns precede the transmit bytes.
        let tx = cols.nth(7).and_then(u64_of)?;
        Some((name, rx, tx))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_net_dev() {
        let buf = b"Inter-|   Receive                                                |  Transmit\n\
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
    lo:  1000      10    0    0    0     0          0         0     1000      10    0    0    0     0       0          0\n\
wlp2s0: 123456789 1000 0 0 0 0 0 0 987654 900 0 0 0 0 0 0\n";
        let v: Vec<_> = parse_net_dev(buf).collect();
        assert_eq!(v, [("lo", 1000, 1000), ("wlp2s0", 123_456_789, 987_654)]);
    }
}
