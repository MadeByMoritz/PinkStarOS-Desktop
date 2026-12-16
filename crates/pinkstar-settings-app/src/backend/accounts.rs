// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The user account: login name, full name and picture, read from the
//! password database and AccountsService, changed through AccountsService.
//! Everything here blocks on D-Bus and runs on worker threads.

use std::path::Path;
use std::sync::Arc;

use image::RgbaImage;
use pinkstar_auth::users::{self, accounts::AccountsError, accounts::AccountsService};
use pinkstar_i18n::tr;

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
        return with_face(user);
    };
    if !account.real_name.trim().is_empty() {
        user.real_name = account.real_name;
    }
    if let Some(img) = account.icon_file.and_then(|p| thumbs::avatar(&p).ok()) {
        user.avatar = Avatar::Picture(Arc::new(img));
    }
    user
}

/// The home directory of `login` from the password database.
fn home_of(login: &str) -> Option<std::path::PathBuf> {
    users::lookup_user(login).map(|p| p.home)
}

/// `user` with the picture from `~/.face`, the fallback every desktop
/// reads when AccountsService is missing or has none.
fn with_face(mut user: User) -> User {
    let face = home_of(&user.login).and_then(|h| users::face_file(&h));
    if let Some(img) = face.and_then(|p| thumbs::avatar(&p).ok()) {
        user.avatar = Avatar::Picture(Arc::new(img));
    }
    user
}

/// Everyone who can sign in, from AccountsService or, without it, the
/// password database.
pub fn list() -> Vec<User> {
    let (accounts, _) = users::login_users();
    accounts
        .into_iter()
        .map(|a| {
            let picture = a
                .icon_file
                .as_deref()
                .and_then(|p| thumbs::avatar(p).ok())
                .map(|img| Avatar::Picture(Arc::new(img)));
            User {
                avatar: picture.unwrap_or(Avatar::Builtin(a.default_avatar())),
                real_name: a.real_name,
                login: a.name,
            }
        })
        .collect()
}

fn explain(e: &str) -> String {
    if e.contains("PermissionDenied") || e.contains("NotAuthorized") {
        tr("Die Berechtigung fehlt.").to_owned()
    } else if e.contains("ServiceUnknown") || e.contains("NameHasNoOwner") {
        tr("Der Kontodienst des Systems läuft nicht.").to_owned()
    } else {
        tr!("Kontodienst: {fehler}", fehler = e)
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
    call.map_err(|e| explain(&e.to_string()))
}

/// Store `png` as the picture of `login`. AccountsService copies the file,
/// so it can stay in the cache directory.
pub fn set_picture(login: &str, png: &[u8], cache: &Path) -> Result<(), String> {
    let file = cache.join("avatar.png");
    std::fs::create_dir_all(cache)
        .and_then(|()| std::fs::write(&file, png))
        .map_err(|e| e.to_string())?;
    match AccountsService::connect().and_then(|a| a.set_icon_file(login, &file)) {
        Ok(()) => Ok(()),
        // No account service on this system: the picture goes to
        // `~/.face`, where the start menu and the login screen look next.
        Err(AccountsError::Unavailable(_)) => {
            let home =
                home_of(login).ok_or_else(|| tr("Der Benutzerordner ist unbekannt.").to_owned())?;
            write_face(&home, png)
        }
        Err(e) => Err(explain(&e.to_string())),
    }
}

/// Writes `png` as `~/.face` of `home`, replacing it in one step.
pub fn write_face(home: &Path, png: &[u8]) -> Result<(), String> {
    pinkstar_settings::atomic::write_atomic(&home.join(users::FACE_FILE), png)
        .map_err(|e| e.to_string())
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
    fn the_face_file_is_written_whole() {
        let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        write_face(home.path(), b"eins").unwrap_or_else(|e| panic!("{e}"));
        write_face(home.path(), b"zwei").unwrap_or_else(|e| panic!("{e}"));
        let face = users::face_file(home.path()).unwrap_or_else(|| panic!("no face"));
        assert_eq!(std::fs::read(face).unwrap_or_default(), b"zwei");
    }

    #[test]
    fn errors_are_explained() {
        assert_eq!(
            explain("org.freedesktop.Accounts.Error.PermissionDenied: no"),
            "Die Berechtigung fehlt."
        );
        assert!(explain("boom").starts_with("Kontodienst"));
    }

    #[test]
    fn the_passwd_entry_of_this_process_has_a_login() {
        assert!(!from_passwd().login.is_empty());
    }
}
