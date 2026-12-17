// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Packs the towns of GeoNames with their time zones for `orbit-timezone`.
//!
//! The list is `cities15000.txt` from
//! <https://download.geonames.org/export/dump/> (CC BY 4.0, see
//! `CREDITS.md`). The format is described in `orbit-timezone/src/zones.rs`.

use std::collections::BTreeSet;
use std::path::Path;

use crate::{Context, Error, Result};

const OUT: &str = "crates/orbit-timezone/data/towns.bin";
const LATITUDE: usize = 4;
const LONGITUDE: usize = 5;
const ZONE: usize = 17;

fn pack(text: &str) -> Result<Vec<u8>> {
    let mut towns = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let columns: Vec<&str> = line.split('\t').collect();
        let degrees = |i: usize| -> Result<i16> {
            let value: f64 = columns
                .get(i)
                .and_then(|c| c.parse().ok())
                .ok_or_else(|| Error::new(format!("line {}: no coordinates", n + 1)))?;
            // At most 180 degrees, so it fits.
            Ok((value * 100.0).round() as i16)
        };
        let zone = columns
            .get(ZONE)
            .copied()
            .filter(|z| !z.is_empty())
            .ok_or_else(|| Error::new(format!("line {}: no time zone", n + 1)))?;
        towns.push((zone, degrees(LATITUDE)?, degrees(LONGITUDE)?));
    }
    towns.sort_unstable();
    towns.dedup();
    let zones: Vec<&str> = towns
        .iter()
        .map(|t| t.0)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut out = zones.join("\n").into_bytes();
    out.extend(b"\n\n");
    for (zone, latitude, longitude) in towns {
        let number = zones
            .binary_search(&zone)
            .ok()
            .and_then(|i| u16::try_from(i).ok())
            .ok_or_else(|| Error::new("too many time zones"))?;
        out.extend(latitude.to_le_bytes());
        out.extend(longitude.to_le_bytes());
        out.extend(number.to_le_bytes());
    }
    Ok(out)
}

pub fn build(root: &Path, from: &Path) -> Result<()> {
    let text =
        std::fs::read_to_string(from).context(|| format!("cannot read {}", from.display()))?;
    let out = root.join(OUT);
    std::fs::write(&out, pack(&text)?).context(|| format!("cannot write {}", out.display()))?;
    println!("{}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn towns_are_packed() {
        let line = |lat: &str, lon: &str, zone: &str| {
            format!(
                "1\tA\tA\t\t{lat}\t{lon}{}\t{zone}\t2026-01-01\n",
                "\t".repeat(11)
            )
        };
        let text = line("-1.01", "179.99", "B/B") + &line("2", "-3", "A/A");
        let packed = pack(&text).unwrap_or_default();
        let mut expected = b"A/A\nB/B\n\n".to_vec();
        for (a, b, z) in [(200i16, -300i16, 0u16), (-101, 17999, 1)] {
            expected.extend(a.to_le_bytes());
            expected.extend(b.to_le_bytes());
            expected.extend(z.to_le_bytes());
        }
        assert_eq!(packed, expected);
        assert!(pack("1\tA\n").is_err());
    }
}
