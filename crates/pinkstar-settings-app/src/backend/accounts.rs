// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The user account: login name, full name and picture, read from the
//! password database and AccountsService, changed through AccountsService.
//! Everything here blocks on D-Bus and runs on worker threads.

use std::path::Path;
use std::sync::Arc;

use image::RgbaImage;
use pinkstar_auth::users::{self, accounts::AccountsService};

use super::thumbs;

const DEST: &str = "org.freedesktop.Accounts";
const PATH: &str = "/org/freedesktop/Accounts";
const IFACE: &str = "org.freedesktop.Accounts";
const USER_IFACE: &str = "org.freedesktop.Accounts.User";

/// What the user page shows of the account.
#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub login: String,
    pub real_name: String,
    pub avatar: Avatar,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Avatar {
    /// One of the pictures of [`users::AVATARS`].
    Builtin(&'static str),
    /// A picture file, already scaled to the preview size.
    Picture(Arc<RgbaImage>),
}

impl User {
    /// Shown where the full name is missing.
    pub fn display_name(&self) -> &str {
        if self.real_name.trim().is_empty() {
            &self.login
        } else {
            &self.real_name
        }
    }
}

/// The account from the password database only; fast, for the first frame.
pub fn from_passwd() -> User {
    let uid = rustix::process::getuid().as_raw();
    let pw = users::all_passwd().into_iter().find(|p| p.uid == uid);
    let login = pw.as_ref().map(|p| p.name.clone()).unwrap_or_default();
    User {
        real_name: pw.map(|p| p.real_name().to_owned()).unwrap_or_default(),
        avatar: Avatar::Builtin(users::default_avatar(&login)),
        login,
    }
}

/// `user` completed from AccountsService, when it answers.
pub fn complete(mut user: User) -> User {
    let Ok(account) = AccountsService::connect().and_then(|a| a.find_user(&user.login)) else {
        return user;
    };
    if !account.real_name.trim().is_empty() {
        user.real_name = account.real_name;
    }
    if let Some(img) = account.icon_file.and_then(|p| thumbs::avatar(&p).ok()) {
        user.avatar = Avatar::Picture(Arc::new(img));
    }
    user
}

fn german(e: &str) -> String {
    if e.contains("PermissionDenied") || e.contains("NotAuthorized") {
        "Keine Berechtigung.".to_owned()
    } else if e.contains("ServiceUnknown") || e.contains("NameHasNoOwner") {
        "Der Kontodienst läuft nicht.".to_owned()
    } else {
        format!("Kontodienst: {e}")
    }
}

/// `SetRealName` of AccountsService; polkit lets users change their own.
pub fn set_real_name(login: &str, name: &str) -> Result<(), String> {
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let accounts = zbus::Proxy::new(&conn, DEST, PATH, IFACE).await?;
        let path: zbus::OwnedObjectPath = accounts.call("FindUserByName", &(login,)).await?;
        let user = zbus::Proxy::new(&conn, DEST, path.as_str(), USER_IFACE).await?;
        let () = user.call("SetRealName", &(name,)).await?;
        Ok::<(), zbus::Error>(())
    });
    call.map_err(|e| german(&e.to_string()))
}

/// Store `png` as the picture of `login`. AccountsService copies the file,
/// so it can stay in the cache directory.
pub fn set_picture(login: &str, png: &[u8], cache: &Path) -> Result<(), String> {
    let file = cache.join("avatar.png");
    std::fs::create_dir_all(cache)
        .and_then(|()| std::fs::write(&file, png))
        .map_err(|e| format!("Bild nicht gespeichert: {e}"))?;
    AccountsService::connect()
        .and_then(|a| a.set_icon_file(login, &file))
        .map_err(|e| german(&e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_falls_back_to_the_login() {
        let mut u = User {
            login: "kim".into(),
            real_name: " ".into(),
            avatar: Avatar::Builtin("star"),
        };
        assert_eq!(u.display_name(), "kim");
        u.real_name = "Kim Beispiel".into();
        assert_eq!(u.display_name(), "Kim Beispiel");
    }

    #[test]
    fn errors_read_german() {
        assert_eq!(
            german("org.freedesktop.Accounts.Error.PermissionDenied: no"),
            "Keine Berechtigung."
        );
        assert!(german("boom").starts_with("Kontodienst"));
    }

    #[test]
    fn the_passwd_entry_of_this_process_has_a_login() {
        assert!(!from_passwd().login.is_empty());
    }
}
