// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Which volumes to mount. A volume is mounted once, when it shows up; one
//! the user unmounts stays so until it is plugged in again.

use std::collections::HashSet;

use orbit_files::drives::{Medium, Volume};
use orbit_settings::{Drives, PlugAction};

/// What to do with a medium. Windows do not open by themselves for what was
/// there before the login.
pub fn wish(settings: &Drives, medium: Medium, at_login: bool) -> PlugAction {
    if !settings.automount {
        return PlugAction::Ignore;
    }
    let action = match medium {
        Medium::Disk => settings.disk,
        Medium::Card => settings.card,
        Medium::Disc => settings.disc,
        Medium::Phone => settings.phone,
    };
    match action {
        PlugAction::Open if at_login => PlugAction::Ask,
        action => action,
    }
}

/// What was plugged in at the last look.
#[derive(Debug, Default)]
pub struct Plugged {
    known: HashSet<String>,
}

impl Plugged {
    /// The volumes that are new in `now` and to be mounted: those UDisks2
    /// calls fit for it, which are the ones on drives that come and go.
    /// What was there before the login counts as new, too.
    pub fn arrived<'a>(&mut self, now: &'a [Volume]) -> Vec<&'a Volume> {
        let before = std::mem::replace(
            &mut self.known,
            now.iter().map(|v| v.object_path.clone()).collect(),
        );
        now.iter()
            .filter(|v| !before.contains(&v.object_path))
            .filter(|v| v.auto && !v.system && !v.is_mounted())
            .collect()
    }
}

#[cfg(test)]
pub(crate) fn volume(path: &str) -> Volume {
    Volume {
        object_path: path.into(),
        device: "/dev/sdx1".into(),
        name: "STICK".into(),
        label: "STICK".into(),
        uuid: String::new(),
        fs_type: "vfat".into(),
        size: 16_000_000_000,
        used: None,
        available: None,
        mount_points: Vec::new(),
        removable: true,
        ejectable: true,
        system: false,
        auto: true,
        usb: true,
        read_only: false,
        medium: Medium::Disk,
        icon_name: "drive-removable-media".into(),
        drive: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: Vec<&Volume>) -> Vec<String> {
        list.into_iter().map(|v| v.object_path.clone()).collect()
    }

    #[test]
    fn each_volume_is_mounted_once_per_plugging() {
        let mut p = Plugged::default();
        let mut stick = volume("/a");
        assert_eq!(names(p.arrived(&[stick.clone()])), ["/a"]);
        stick.mount_points = vec!["/media/x".into()];
        assert!(p.arrived(&[stick.clone()]).is_empty());
        // Unmounted by hand: left alone.
        stick.mount_points.clear();
        assert!(p.arrived(&[stick.clone()]).is_empty());
        // Unplugged and plugged in again.
        assert!(p.arrived(&[]).is_empty());
        assert_eq!(names(p.arrived(&[stick])), ["/a"]);
    }

    #[test]
    fn every_medium_has_its_own_action() {
        let mut s = Drives {
            card: PlugAction::Open,
            phone: PlugAction::Ignore,
            ..Drives::default()
        };
        assert_eq!(wish(&s, Medium::Disk, false), PlugAction::Ask);
        assert_eq!(wish(&s, Medium::Disc, false), PlugAction::Ask);
        assert_eq!(wish(&s, Medium::Card, false), PlugAction::Open);
        assert_eq!(wish(&s, Medium::Card, true), PlugAction::Ask, "at login");
        assert_eq!(wish(&s, Medium::Phone, false), PlugAction::Ignore);
        s.automount = false;
        assert_eq!(wish(&s, Medium::Card, false), PlugAction::Ignore);
    }

    #[test]
    fn built_in_and_mounted_drives_are_left_alone() {
        let mut disk = volume("/disk");
        disk.auto = false;
        let mut root = volume("/root");
        root.system = true;
        let mut open = volume("/open");
        open.mount_points = vec!["/mnt".into()];
        assert!(Plugged::default().arrived(&[disk, root, open]).is_empty());
    }
}
