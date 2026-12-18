// SPDX-License-Identifier: LicenseRef-MOL-1.0
use orbit_i18n::tr;
use std::collections::BTreeMap;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Scan,
    Apply,
    Auto(bool),
    Profile(bool),
    Rollback,
}
impl Operation {
    fn arg(self) -> &'static str {
        match self {
            Self::Scan => "plan",
            Self::Apply => "apply",
            Self::Auto(true) => "enable",
            Self::Auto(false) => "disable",
            Self::Profile(true) => "profile-on",
            Self::Profile(false) => "profile-off",
            Self::Rollback => "rollback",
        }
    }
}
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Report {
    pub drivers: Vec<String>,
    pub ready: Vec<String>,
    pub load: Vec<String>,
    pub install: Vec<String>,
    pub unavailable: Vec<String>,
    pub rollback: BTreeMap<String, String>,
    pub automatic: bool,
    pub profile: bool,
    pub sv9: bool,
}
#[derive(serde::Deserialize)]
struct Envelope {
    schema: String,
    plan: Report,
}
fn decode(data: &[u8]) -> Result<Report, String> {
    serde_json::from_slice::<Envelope>(data)
        .ok()
        .filter(|v| v.schema == "zenit-manager-v1")
        .map(|v| v.plan)
        .ok_or_else(|| tr("Zenit 1.1 oder neuer wird benötigt.").to_owned())
}
pub fn run(op: Operation, demo: bool) -> Result<Report, String> {
    if demo {
        if op != Operation::Scan {
            return Err(tr("In der Vorschau sind Änderungen gesperrt.").into());
        }
        return Ok(Report {
            drivers: vec!["i915".into(), "iwlwifi".into(), "hid_rmi".into()],
            ready: vec!["firmware-iwlwifi".into()],
            load: vec![],
            install: vec!["firmware-intel-graphics".into()],
            unavailable: vec![],
            rollback: BTreeMap::new(),
            automatic: false,
            profile: true,
            sv9: true,
        });
    }
    let bin = "/usr/bin/zenit";
    if op != Operation::Scan {
        let result = Command::new("/usr/bin/pkexec")
            .args([bin, "manage", op.arg()])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if !result.status.success() {
            if matches!(result.status.code(), Some(126 | 127)) {
                return Err(tr("Keine Berechtigung oder Vorgang abgebrochen.").into());
            }
            tracing::warn!("Zenit: {}", String::from_utf8_lossy(&result.stderr));
            return Err(tr("Zenit konnte die Änderung nicht abschließen. Paketquellen und Systemprotokoll prüfen.").into());
        }
    }
    let out = Command::new(bin)
        .args(["manage", "plan"])
        .output()
        .map_err(|_| tr("Zenit 1.1 oder neuer wird benötigt.").to_owned())?;
    decode(&out.stdout)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_never_changes_the_host() {
        assert!(run(Operation::Scan, true).is_ok());
        assert!(run(Operation::Apply, true).is_err());
        assert!(run(Operation::Rollback, true).is_err());
    }
    #[test]
    fn rejects_incomplete_reports() {
        assert!(decode(br#"{"schema":"zenit-manager-v1","plan":{}}"#).is_err());
    }
}
