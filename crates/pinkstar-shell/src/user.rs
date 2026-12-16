// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The logged-in user for the start menu header: name from
//! AccountsService or the password database, profile picture from
//! AccountsService, then `~/.face`, then the default avatar of
//! `pinkstar-auth`.

use std::path::Path;

use pinkstar_auth::users;

use crate::panel::UserInfo;

pub fn current_user() -> UserInfo {
    let uid = rustix::process::getuid().as_raw();
    let pw = users::all_passwd().into_iter().find(|p| p.uid == uid);
    let login = pw.as_ref().map(|p| p.name.clone()).unwrap_or_default();
    let account = users::accounts::AccountsService::connect()
        .and_then(|a| a.find_user(&login))
        .ok();
    let real = account
        .as_ref()
        .map(|a| a.display_name().to_owned())
        .or_else(|| pw.as_ref().map(|p| p.real_name().to_owned()))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| login.clone());
    let home = pw.as_ref().map(|p| p.home.clone()).unwrap_or_default();
    let chosen = users::avatar_file(account.and_then(|a| a.icon_file).as_deref(), &home);
    let avatar = chosen.or_else(|| {
        let p = users::default_avatar_path(Path::new(users::AVATAR_DIR), &login);
        p.is_file().then_some(p)
    });
    UserInfo {
        name: real,
        detail: login,
        avatar,
    }
}
