// SPDX-License-Identifier: LicenseRef-MOL-1.0
use orbit_i18n::tr;
use std::collections::BTreeMap;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Scan,
    Bios,
    Wizard,
    Apply,
    Auto(bool),
    Profile(bool),
    Rollback,
}
impl Operation {
    fn arg(self) -> &'static str {
        match self {
            Self::Scan | Self::Bios | Self::Wizard => "plan",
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
pub struct Bios {
    pub current: String,
    pub state: String,
    pub power_ok: bool,
    pub available: Option<String>,
}
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Report {
    #[serde(default)]
    pub laptop: bool,
    #[serde(default)]
    pub platform: Vec<String>,
    #[serde(default)]
    pub cpu: Option<String>,
    #[serde(skip)]
    pub bios: Option<Bios>,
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
        if !matches!(op, Operation::Scan | Operation::Bios) {
            return Err(tr("In der Vorschau sind Änderungen gesperrt.").into());
        }
        return Ok(Report {
            laptop: true,
            cpu: Some("intel-microcode".into()),
            platform: vec!["panasonic_laptop".into()],
            bios: (op == Operation::Bios).then(|| Bios {
                current: "1.03".into(),
                state: "available".into(),
                power_ok: true,
                available: Some("1.04".into()),
            }),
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
    if op == Operation::Wizard {
        let lang = if orbit_i18n::language() == orbit_i18n::Language::German {
            "de_DE.UTF-8"
        } else {
            "en_US.UTF-8"
        };
        let status = Command::new("/usr/bin/komet")
            .args([
                "--title",
                "Zenit · BIOS / UEFI",
                "-e",
                bin,
                "bios",
                "wizard",
            ])
            .env("LANG", lang)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(tr("Der BIOS-Assistent konnte nicht gestartet werden.").into());
        }
    } else if matches!(
        op,
        Operation::Apply | Operation::Auto(_) | Operation::Profile(_) | Operation::Rollback
    ) {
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
    let mut report = decode(&out.stdout)?;
    if matches!(op, Operation::Bios | Operation::Wizard) {
        let result = Command::new(bin)
            .args(["bios", "status"])
            .output()
            .map_err(|e| e.to_string())?;
        report.bios = Some(
            serde_json::from_slice(&result.stdout)
                .map_err(|_| tr("Für die BIOS-Prüfung wird Zenit 1.2 benötigt.").to_owned())?,
        );
    }
    Ok(report)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_never_changes_the_host() {
        assert!(run(Operation::Scan, true).is_ok());
        assert!(run(Operation::Apply, true).is_err());
        assert!(run(Operation::Bios, true).is_ok_and(|r| r.bios.is_some()));
        assert!(run(Operation::Wizard, true).is_err());
        assert!(run(Operation::Rollback, true).is_err());
    }
    #[test]
    fn rejects_incomplete_reports() {
        assert!(decode(br#"{"schema":"zenit-manager-v1","plan":{}}"#).is_err());
    }
}
