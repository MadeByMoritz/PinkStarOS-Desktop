// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The user account: login name, full name and picture, read from the
//! password database and AccountsService, changed through AccountsService.
//! Everything here blocks on D-Bus and runs on worker threads.

use std::path::Path;
use std::sync::Arc;

use image::RgbaImage;
use orbit_auth::users::{self, accounts::AccountsError, accounts::AccountsService};
use orbit_i18n::tr;

use super::thumbs;
use zbus::proxy::MethodFlags;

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
    pub uid: u32,
    /// May change the system.
    pub admin: bool,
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
        admin: is_admin(&read_groups(), &login),
        uid,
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
    let groups = read_groups();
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
                uid: users::lookup_user(&a.name).map_or(u32::MAX, |p| p.uid),
                admin: is_admin(&groups, &a.name),
                login: a.name,
            }
        })
        .collect()
}

fn read_groups() -> String {
    std::fs::read_to_string("/etc/group").unwrap_or_default()
}

/// Whether `login` is in a group that may change the system; `groups` is
/// the text of `/etc/group`.
fn is_admin(groups: &str, login: &str) -> bool {
    groups.lines().any(|line| {
        let mut fields = line.split(':');
        matches!(fields.next(), Some("sudo" | "wheel"))
            && fields
                .nth(2)
                .is_some_and(|members| members.split(',').any(|m| m == login))
    })
}

/// Why `name` cannot be the login name of a new account.
pub fn login_problem(name: &str, taken: &[User]) -> Option<&'static str> {
    let mut letters = name.chars();
    let fine = letters.next().is_some_and(|c| c.is_ascii_lowercase())
        && letters.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
        && name.len() <= 32;
    if !fine {
        Some(tr("Der Anmeldename beginnt mit einem kleinen Buchstaben und besteht aus a bis z, 0 bis 9, - und _."))
    } else if taken.iter().any(|u| u.login == name) || users::lookup_user(name).is_some() {
        Some(tr("Diesen Anmeldenamen gibt es schon."))
    } else {
        None
    }
}

/// A change to the accounts of the machine.
#[derive(Debug, Clone)]
pub enum Change {
    Create {
        login: String,
        real_name: String,
        password: String,
        admin: bool,
    },
    Delete {
        uid: u32,
        /// The home folder goes with it.
        files: bool,
    },
    Admin {
        login: String,
        admin: bool,
    },
    /// Who is signed in after switching on.
    Autologin(Option<String>),
}

/// Calls a method of the account service that may ask for a password.
async fn asking<B, R>(proxy: &zbus::Proxy<'_>, method: &str, body: &B) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    proxy
        .call_with_flags(method, MethodFlags::ALLOW_INTERACTIVE_AUTH, body)
        .await?
        .ok_or(zbus::Error::InvalidReply)
}

/// Carries out `change`; blocks while a password is asked for.
pub fn change(change: &Change) -> Result<(), String> {
    if let Change::Autologin(user) = change {
        let args: Vec<&str> = match user {
            Some(name) => vec!["autologin", "user", name],
            None => vec!["autologin", "off"],
        };
        return super::admin::run(&args);
    }
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let accounts = zbus::Proxy::new(&conn, DEST, PATH, IFACE).await?;
        match change {
            Change::Create {
                login,
                real_name,
                password,
                admin,
            } => {
                let hash = super::password::hash(password)
                    .ok_or_else(|| zbus::Error::Failure("crypt".into()))?;
                let body = (login.as_str(), real_name.as_str(), i32::from(*admin));
                let path: zbus::OwnedObjectPath = asking(&accounts, "CreateUser", &body).await?;
                let user = zbus::Proxy::new(&conn, DEST, path.as_str(), USER_IFACE).await?;
                let () = asking(&user, "SetPassword", &(hash.as_str(), "")).await?;
            }
            Change::Delete { uid, files } => {
                let () = asking(&accounts, "DeleteUser", &(i64::from(*uid), *files)).await?;
            }
            Change::Admin { login, admin } => {
                let path: zbus::OwnedObjectPath =
                    accounts.call("FindUserByName", &(login.as_str(),)).await?;
                let user = zbus::Proxy::new(&conn, DEST, path.as_str(), USER_IFACE).await?;
                let () = asking(&user, "SetAccountType", &(i32::from(*admin),)).await?;
            }
            Change::Autologin(_) => {}
        }
        Ok::<(), zbus::Error>(())
    });
    call.map_err(|e| explain(&e.to_string()))
}

/// Who is signed in after switching on, from the file of the login daemon.
pub fn autologin() -> Option<String> {
    let text = std::fs::read_to_string("/etc/pinkstaros/autologin").ok()?;
    let name = text.trim();
    (!name.is_empty()).then(|| name.to_owned())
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
    orbit_settings::atomic::write_atomic(&home.join(users::FACE_FILE), png)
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
            uid: 1000,
            admin: false,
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
    fn administrators_are_in_the_group() {
        let groups = "root:x:0:\nsudo:x:27:kim,robin\nkino:x:1001:gast\n";
        assert!(is_admin(groups, "robin"));
        assert!(!is_admin(groups, "gast"));
        assert!(!is_admin(groups, "ki"));
    }

    #[test]
    fn login_names_follow_the_rules_of_the_system() {
        for good in ["kim-beispiel", "k", "kim_2"] {
            assert_eq!(login_problem(good, &[]), None, "{good}");
        }
        for bad in ["", "Kim", "2kim", "kim beispiel", "jörg", "-kim", "root"] {
            assert!(login_problem(bad, &[]).is_some(), "{bad}");
        }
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
