// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Local time of the machine for the clock on the time page.

use std::time::{SystemTime, UNIX_EPOCH};

// POSIX and part of glibc, but the libc crate declares it only for Windows.
extern "C" {
    fn tzset();
}

/// Seconds since the epoch, UTC.
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Offset of local time from UTC at `secs`, from the zone of the process.
pub fn utc_offset(secs: i64) -> Option<i32> {
    let t = libc::time_t::try_from(secs).ok()?;
    // SAFETY: `tm` is plain data that localtime_r fills; both pointers are
    // valid for the call, and the _r variant writes no shared buffer.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return None;
        }
        tm
    };
    i32::try_from(tm.tm_gmtoff).ok()
}

/// Read the time zone again after timedated changed `/etc/localtime`;
/// localtime_r alone keeps the zone it loaded first.
pub fn reload_zone() {
    // SAFETY: tzset rereads TZ and the zone file under libc's zone lock;
    // its only hazard, a concurrent setenv of TZ, never happens here.
    unsafe { tzset() };
}

/// Local wall clock seconds: UTC plus the zone offset.
pub fn local_now() -> i64 {
    let now = unix_now();
    now + i64::from(utc_offset(now).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_time_is_within_a_day_of_utc() {
        let now = unix_now();
        assert!(now > 1_600_000_000);
        let off = utc_offset(now).unwrap_or(0);
        assert!(off.abs() <= 14 * 3600);
        assert!((local_now() - now - i64::from(off)).abs() <= 2);
    }
}
