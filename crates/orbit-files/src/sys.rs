// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The few C library calls without a safe Rust equivalent: user and group
//! names (NSS, so LDAP or systemd-userdb accounts work too) and local time.

use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::{Arc, Mutex};

fn lookup_user(uid: u32) -> Option<String> {
    let mut buf: Vec<libc::c_char> = vec![0; 1024];
    loop {
        // SAFETY: `passwd` is plain old data; all-zero is a valid value that
        // getpwuid_r overwrites.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: all pointers are valid for the duration of the call and
        // `buf.len()` is the real size of the buffer.
        let rc =
            unsafe { libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr(), buf.len(), &mut result) };
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || result.is_null() || pwd.pw_name.is_null() {
            return None;
        }
        // SAFETY: on success pw_name points to a NUL-terminated string
        // inside `buf`, which is still alive.
        let name = unsafe { CStr::from_ptr(pwd.pw_name) };
        return Some(name.to_string_lossy().into_owned());
    }
}

fn lookup_group(gid: u32) -> Option<String> {
    let mut buf: Vec<libc::c_char> = vec![0; 1024];
    loop {
        // SAFETY: `group` is plain old data; all-zero is a valid value.
        let mut grp: libc::group = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::group = std::ptr::null_mut();
        // SAFETY: as in `lookup_user`.
        let rc =
            unsafe { libc::getgrgid_r(gid, &mut grp, buf.as_mut_ptr(), buf.len(), &mut result) };
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || result.is_null() || grp.gr_name.is_null() {
            return None;
        }
        // SAFETY: as in `lookup_user`.
        let name = unsafe { CStr::from_ptr(grp.gr_name) };
        return Some(name.to_string_lossy().into_owned());
    }
}

type NameMap = HashMap<u32, Option<Arc<str>>>;

#[derive(Debug, Default)]
struct Names {
    users: NameMap,
    groups: NameMap,
}

/// Cache of user and group names. NSS lookups can be slow (network
/// directories), and a listing of 100k files has only a handful of owners.
#[derive(Debug, Clone, Default)]
pub struct OwnerCache {
    inner: Arc<Mutex<Names>>,
}

impl OwnerCache {
    /// Empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Name of a user ID, `None` if unknown.
    pub fn user(&self, uid: u32) -> Option<Arc<str>> {
        let Ok(mut guard) = self.inner.lock() else {
            return lookup_user(uid).map(Arc::from);
        };
        guard
            .users
            .entry(uid)
            .or_insert_with(|| lookup_user(uid).map(Arc::from))
            .clone()
    }

    /// Name of a group ID, `None` if unknown.
    pub fn group(&self, gid: u32) -> Option<Arc<str>> {
        let Ok(mut guard) = self.inner.lock() else {
            return lookup_group(gid).map(Arc::from);
        };
        guard
            .groups
            .entry(gid)
            .or_insert_with(|| lookup_group(gid).map(Arc::from))
            .clone()
    }
}

/// A calendar date and time without time zone, as used by `.trashinfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalDateTime {
    /// Year, e.g. 2026.
    pub year: i32,
    /// Month 1..=12.
    pub month: u8,
    /// Day 1..=31.
    pub day: u8,
    /// Hour 0..=23.
    pub hour: u8,
    /// Minute 0..=59.
    pub minute: u8,
    /// Second 0..=60.
    pub second: u8,
}

impl LocalDateTime {
    /// Converts Unix seconds into local time.
    pub fn from_unix(secs: i64) -> Option<Self> {
        let t: libc::time_t = secs;
        // SAFETY: `tm` is plain old data, all-zero is valid.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are valid; localtime_r is the thread-safe
        // variant that writes only into `tm`.
        let res = unsafe { libc::localtime_r(&t, &mut tm) };
        if res.is_null() {
            return None;
        }
        Some(Self {
            year: tm.tm_year + 1900,
            month: u8::try_from(tm.tm_mon + 1).ok()?,
            day: u8::try_from(tm.tm_mday).ok()?,
            hour: u8::try_from(tm.tm_hour).ok()?,
            minute: u8::try_from(tm.tm_min).ok()?,
            second: u8::try_from(tm.tm_sec).ok()?,
        })
    }

    /// The current local time.
    pub fn now() -> Option<Self> {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        Self::from_unix(i64::try_from(secs).ok()?)
    }

    /// Unix seconds of this local time (via `mktime`, so DST is honoured).
    pub fn to_unix(self) -> Option<i64> {
        // SAFETY: plain old data.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = self.year - 1900;
        tm.tm_mon = i32::from(self.month) - 1;
        tm.tm_mday = i32::from(self.day);
        tm.tm_hour = i32::from(self.hour);
        tm.tm_min = i32::from(self.minute);
        tm.tm_sec = i32::from(self.second);
        tm.tm_isdst = -1;
        // SAFETY: `tm` is a valid, initialized struct; mktime normalizes it.
        let t = unsafe { libc::mktime(&mut tm) };
        (t != -1).then_some(t)
    }

    /// Parses `YYYY-MM-DDThh:mm:ss` (RFC 3339 without zone).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let (date, time) = s.split_once('T')?;
        let mut d = date.split('-');
        let year = d.next()?.parse().ok()?;
        let month: u8 = d.next()?.parse().ok()?;
        let day: u8 = d.next()?.parse().ok()?;
        // Fractions of a second or a zone suffix are tolerated and ignored.
        let time = time.get(..8)?;
        let mut t = time.split(':');
        let hour: u8 = t.next()?.parse().ok()?;
        let minute: u8 = t.next()?.parse().ok()?;
        let second: u8 = t.next()?.parse().ok()?;
        if d.next().is_some()
            || !(1..=12).contains(&month)
            || !(1..=31).contains(&day)
            || hour > 23
            || minute > 59
            || second > 60
        {
            return None;
        }
        Some(Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
        })
    }
}

impl std::fmt::Display for LocalDateTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

/// The real user ID of this process.
pub fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn names_resolve() {
        let c = OwnerCache::new();
        assert_eq!(c.user(0).as_deref(), Some("root"));
        assert!(c.group(0).is_some());
        assert!(c.user(uid()).is_some());
        assert_eq!(c.user(4_000_000_000), None);
    }

    #[test]
    fn datetime_roundtrip() {
        let d = LocalDateTime::parse("2004-08-31T22:32:08").unwrap();
        assert_eq!(d.to_string(), "2004-08-31T22:32:08");
        let unix = d.to_unix().unwrap();
        assert_eq!(LocalDateTime::from_unix(unix).unwrap(), d);
        assert!(LocalDateTime::parse("2004-13-01T00:00:00").is_none());
        assert!(LocalDateTime::parse("garbage").is_none());
        assert!(LocalDateTime::parse("2004-08-31T22:32").is_none());
        assert!(LocalDateTime::now().is_some());
    }
}
