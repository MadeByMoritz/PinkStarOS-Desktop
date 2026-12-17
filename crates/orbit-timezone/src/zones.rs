// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Which time zone counts at a place: that of the nearest town. The towns
//! are those of GeoNames with more than 15 000 people; `xtask-assets towns`
//! packs them.

use std::path::Path;

/// Names of the zones, one per line, an empty line, then six bytes per
/// town: latitude and longitude in hundredths of a degree and the number
/// of the zone, all little endian.
const TOWNS: &[u8] = include_bytes!("../data/towns.bin");
const RECORD: usize = 6;
const EARTH_KM: f64 = 6371.0;
/// A place known worse than this says nothing about the zone.
const WORST_KM: f64 = 500.0;

/// A place on earth, in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub latitude: f64,
    pub longitude: f64,
    /// How far off it may be, in metres.
    pub accuracy: f64,
}

fn parts() -> (Vec<&'static str>, &'static [u8]) {
    let end = TOWNS
        .windows(2)
        .position(|w| w == b"\n\n")
        .unwrap_or_default();
    let names = std::str::from_utf8(&TOWNS[..end]).unwrap_or_default();
    (
        names.lines().collect(),
        TOWNS.get(end + 2..).unwrap_or_default(),
    )
}

/// Distance on the globe in kilometres.
fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat_a, lat_b) = (a.0.to_radians(), b.0.to_radians());
    let lat = ((lat_b - lat_a) / 2.0).sin();
    let lon = ((b.1 - a.1).to_radians() / 2.0).sin();
    let h = lat * lat + lat_a.cos() * lat_b.cos() * lon * lon;
    2.0 * EARTH_KM * h.sqrt().min(1.0).asin()
}

/// How far the nearest town of every zone is, nearest first.
fn around(place: &Place) -> Vec<(&'static str, f64)> {
    let (names, towns) = parts();
    let mut nearest = vec![f64::INFINITY; names.len()];
    let here = (place.latitude, place.longitude);
    for t in towns.as_chunks::<RECORD>().0 {
        let degrees = |i: usize| f64::from(i16::from_le_bytes([t[i], t[i + 1]])) / 100.0;
        let zone = usize::from(u16::from_le_bytes([t[4], t[5]]));
        if let Some(best) = nearest.get_mut(zone) {
            *best = best.min(distance(here, (degrees(0), degrees(2))));
        }
    }
    let mut out: Vec<_> = names.into_iter().zip(nearest).collect();
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

/// The rule for the time from now on, as it ends every zone file.
fn rule(dir: &Path, zone: &str) -> Option<String> {
    let data = std::fs::read(dir.join(zone)).ok()?;
    if !data.starts_with(b"TZif") {
        return None;
    }
    let text = data.strip_suffix(b"\n")?;
    let start = text.iter().rposition(|b| *b == b'\n')? + 1;
    String::from_utf8(text[start..].to_vec()).ok()
}

/// The zone to change to, or `None` to leave it: because it is right,
/// because clocks show the same there, or because the place is not known
/// well enough to tell. `dir` is the time zone database.
pub fn wanted(place: &Place, current: &str, dir: &Path) -> Option<&'static str> {
    let known = [place.latitude, place.longitude, place.accuracy]
        .iter()
        .all(|v| v.is_finite());
    let blur = place.accuracy.max(0.0) / 1000.0;
    if !known || blur > WORST_KM {
        return None;
    }
    let around = around(place);
    let (zone, _) = *around.first()?;
    let new = rule(dir, zone)?;
    let Some(now) = rule(dir, current) else {
        return Some(zone);
    };
    let same = around
        .iter()
        .take_while(|(_, km)| *km <= blur)
        .any(|(z, _)| rule(dir, z).is_some_and(|r| r == now));
    (new != now && !same).then_some(zone)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(latitude: f64, longitude: f64) -> Place {
        Place {
            latitude,
            longitude,
            accuracy: 1000.0,
        }
    }

    #[test]
    fn towns_have_their_zone() {
        for (lat, lon, zone) in [
            (52.52, 13.40, "Europe/Berlin"),
            (48.14, 11.58, "Europe/Berlin"),
            (51.51, -0.13, "Europe/London"),
            (19.08, 72.88, "Asia/Kolkata"),
            (28.61, 77.21, "Asia/Kolkata"),
            (27.71, 85.32, "Asia/Kathmandu"),
            (40.71, -74.01, "America/New_York"),
            (33.45, -112.07, "America/Phoenix"),
            (-33.87, 151.21, "Australia/Sydney"),
            (-17.71, 178.06, "Pacific/Fiji"),
        ] {
            assert_eq!(around(&at(lat, lon))[0].0, zone);
        }
        let (names, towns) = parts();
        assert!(names.len() > 300 && towns.len() / RECORD > 30_000);
        assert_eq!(towns.len() % RECORD, 0);
    }

    #[test]
    fn distances_go_around_the_globe() {
        assert!((distance((52.52, 13.40), (48.14, 11.58)) - 504.0).abs() < 5.0);
        assert!(distance((0.0, 179.9), (0.0, -179.9)) < 25.0);
    }

    /// Needs the time zone database, which every Debian has.
    #[test]
    fn only_another_time_is_a_reason_to_change() {
        let dir = Path::new("/usr/share/zoneinfo");
        if !dir.join("Europe/Berlin").exists() {
            return;
        }
        let munich = at(48.14, 11.58);
        assert_eq!(wanted(&munich, "Europe/Berlin", dir), None);
        assert_eq!(wanted(&munich, "Europe/Vienna", dir), None);
        assert_eq!(wanted(&munich, "Europe/London", dir), Some("Europe/Berlin"));
        assert_eq!(wanted(&munich, "No/Such", dir), Some("Europe/Berlin"));
        // Calais, known to 100 km: England is as likely.
        let mut calais = at(50.95, 1.86);
        assert_eq!(wanted(&calais, "Europe/London", dir), Some("Europe/Paris"));
        calais.accuracy = 100_000.0;
        assert_eq!(wanted(&calais, "Europe/London", dir), None);
        calais.accuracy = 3_000_000.0;
        assert_eq!(wanted(&calais, "Asia/Tokyo", dir), None);
        calais.accuracy = f64::NAN;
        assert_eq!(wanted(&calais, "Asia/Tokyo", dir), None);
    }
}
