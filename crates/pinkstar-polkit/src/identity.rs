// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Identities polkit offers for authentication: users directly, groups
//! (such as `sudo`) expanded to their members, as the dialog lists people,
//! not groups.

use std::collections::HashMap;

use pinkstar_auth::users::{all_passwd, group_list, LoginDefs, Passwd};
use zbus::{OwnedVariant, Variant};

/// A user who can authenticate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// User ID.
    pub uid: u32,
    /// Login name, passed to the helper.
    pub name: String,
    /// Full name, empty when unknown.
    pub real_name: String,
}

impl Identity {
    /// Real name, or the login name without one.
    pub fn display_name(&self) -> &str {
        if self.real_name.trim().is_empty() {
            &self.name
        } else {
            &self.real_name
        }
    }

    fn from_passwd(p: &Passwd) -> Self {
        Self {
            uid: p.uid,
            name: p.name.clone(),
            real_name: p.real_name().to_owned(),
        }
    }
}

/// An identity as polkit sends it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RawIdentity {
    /// `unix-user` with `uid`.
    User(u32),
    /// `unix-group` with `gid`.
    Group(u32),
}

fn number(v: &Variant<'_>) -> Option<u32> {
    match v {
        Variant::U32(n) => Some(*n),
        Variant::I32(n) => u32::try_from(*n).ok(),
        Variant::Variant(inner) => number(inner),
        _ => None,
    }
}

/// Parses the `a(sa{sv})` identities of `BeginAuthentication`; unknown
/// kinds (`unix-netgroup`) are skipped.
pub fn parse_identities(raw: &[(String, HashMap<String, OwnedVariant>)]) -> Vec<RawIdentity> {
    raw.iter()
        .filter_map(|(kind, details)| match kind.as_str() {
            "unix-user" => details
                .get("uid")
                .and_then(|v| number(v))
                .map(RawIdentity::User),
            "unix-group" => details
                .get("gid")
                .and_then(|v| number(v))
                .map(RawIdentity::Group),
            _ => None,
        })
        .collect()
}

/// Resolves identities to users: groups become the regular users and root
/// among their members. Duplicates are removed, the order is kept.
pub fn expand(
    raw: &[RawIdentity],
    passwd: &[Passwd],
    defs: &LoginDefs,
    groups_of: impl Fn(&Passwd) -> Vec<u32>,
) -> Vec<Identity> {
    let mut out: Vec<Identity> = Vec::new();
    let mut push = |id: Identity| {
        if !out.iter().any(|o| o.uid == id.uid) {
            out.push(id);
        }
    };
    for r in raw {
        match r {
            RawIdentity::User(uid) => {
                if let Some(p) = passwd.iter().find(|p| p.uid == *uid) {
                    push(Identity::from_passwd(p));
                }
            }
            RawIdentity::Group(gid) => {
                for p in passwd
                    .iter()
                    .filter(|p| p.uid == 0 || (defs.is_regular(p.uid) && !p.has_nologin_shell()))
                {
                    if p.gid == *gid || groups_of(p).contains(gid) {
                        push(Identity::from_passwd(p));
                    }
                }
            }
        }
    }
    out
}

/// Expands with the system's password and group databases.
pub fn expand_system(raw: &[RawIdentity]) -> Vec<Identity> {
    expand(raw, &all_passwd(), &LoginDefs::load(), |p| {
        group_list(&p.name, p.gid)
    })
}

/// The identity to preselect: the user running the agent if listed, else
/// the first one.
pub fn default_index(ids: &[Identity], own_uid: u32) -> usize {
    ids.iter().position(|i| i.uid == own_uid).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn pw(name: &str, uid: u32, gid: u32, gecos: &str, shell: &str) -> Passwd {
        Passwd {
            name: name.into(),
            uid,
            gid,
            gecos: gecos.into(),
            home: PathBuf::from("/home").join(name),
            shell: PathBuf::from(shell),
        }
    }

    fn ov<'a>(v: impl Into<Variant<'a>>) -> OwnedVariant {
        OwnedVariant::try_from(v.into()).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn parses_identities() {
        let raw = vec![
            (
                "unix-user".to_owned(),
                HashMap::from([("uid".to_owned(), ov(1000u32))]),
            ),
            (
                "unix-group".to_owned(),
                HashMap::from([("gid".to_owned(), ov(27u32))]),
            ),
            (
                "unix-netgroup".to_owned(),
                HashMap::from([("name".to_owned(), ov("x"))]),
            ),
            ("unix-user".to_owned(), HashMap::new()),
        ];
        assert_eq!(
            parse_identities(&raw),
            [RawIdentity::User(1000), RawIdentity::Group(27)]
        );
    }

    #[test]
    fn expands_groups() {
        let passwd = vec![
            pw("root", 0, 0, "root", "/bin/bash"),
            pw("daemon", 1, 1, "", "/usr/sbin/nologin"),
            pw("anna", 1000, 1000, "Anna Beispiel,,,", "/bin/bash"),
            pw("ben", 1001, 1001, "", "/bin/bash"),
            pw("svc", 1002, 27, "", "/usr/sbin/nologin"),
        ];
        let defs = LoginDefs::parse("UID_MIN 1000\nUID_MAX 60000\n");
        let groups = |p: &Passwd| {
            if p.name == "anna" || p.name == "daemon" {
                vec![p.gid, 27]
            } else {
                vec![p.gid]
            }
        };
        let ids = expand(
            &[
                RawIdentity::Group(27),
                RawIdentity::User(0),
                RawIdentity::User(1000),
            ],
            &passwd,
            &defs,
            groups,
        );
        let names: Vec<_> = ids.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["anna", "root"]);
        assert_eq!(ids[0].display_name(), "Anna Beispiel");
        assert_eq!(ids[1].display_name(), "root");
        assert_eq!(default_index(&ids, 0), 1);
        assert_eq!(default_index(&ids, 4242), 0);
        assert!(expand(&[RawIdentity::User(5555)], &passwd, &defs, groups).is_empty());
    }
}
