// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The real libpam binding against test services in a private config
//! directory (`pam_start_confdir`). Only modules that work without root are
//! used: pam_permit, pam_deny, pam_echo, pam_exec. No real account password
//! is involved anywhere.
#![cfg(feature = "pam")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pinkstar_auth::flow::{self, FailureReason, FlowOptions};
use pinkstar_auth::pam::{
    ConvError, Converse, CredAction, Item, PamErrorKind, PamFactory, SystemPam,
};
use pinkstar_auth::{Event, Secret, Transaction, TransactionOptions};

/// Test-only password for the pam_exec service; it guards nothing.
const TEST_SECRET: &str = "TestSecret-Ok";

fn confdir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let w = |name: &str, body: &str| std::fs::write(dir.path().join(name), body).unwrap();
    w(
        "permit",
        "auth required pam_permit.so\naccount required pam_permit.so\npassword required pam_permit.so\nsession required pam_permit.so\n",
    );
    w(
        "deny",
        "auth required pam_deny.so\naccount required pam_deny.so\n",
    );
    w(
        "echo",
        "auth optional pam_echo.so Welcome %u\nauth required pam_permit.so\naccount required pam_permit.so\n",
    );
    if let Some(grep) = grep() {
        w(
            "exec",
            &format!(
                "auth required pam_exec.so expose_authtok quiet {grep} -q -a -F {TEST_SECRET}\naccount required pam_permit.so\n"
            ),
        );
    }
    dir
}

fn grep() -> Option<&'static str> {
    ["/usr/bin/grep", "/bin/grep"]
        .into_iter()
        .find(|p| Path::new(p).exists())
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

struct Conv {
    answers: Vec<&'static str>,
    log: Log,
}

impl Converse for Conv {
    fn prompt(&mut self, echo: bool, text: &str) -> Result<Secret, ConvError> {
        self.log
            .0
            .lock()
            .unwrap()
            .push(format!("prompt({echo}):{text}"));
        if self.answers.is_empty() {
            return Err(ConvError);
        }
        Ok(Secret::from(self.answers.remove(0)))
    }
    fn info(&mut self, text: &str) -> Result<(), ConvError> {
        self.log.0.lock().unwrap().push(format!("info:{text}"));
        Ok(())
    }
    fn error(&mut self, text: &str) -> Result<(), ConvError> {
        self.log.0.lock().unwrap().push(format!("error:{text}"));
        Ok(())
    }
}

fn conv(answers: &[&'static str]) -> (Box<Conv>, Log) {
    let log = Log::default();
    (
        Box::new(Conv {
            answers: answers.to_vec(),
            log: log.clone(),
        }),
        log,
    )
}

#[test]
fn permit_service_full_cycle() {
    let dir = confdir();
    let pam = SystemPam::with_confdir(dir.path());
    let (c, _) = conv(&[]);
    let mut h = pam.start("permit", Some("pinkstar-test-user"), c).unwrap();
    h.set_item(Item::Tty("tty9")).unwrap();
    h.set_item(Item::RemoteUser("someone")).unwrap();
    assert_eq!(h.user().as_deref(), Some("pinkstar-test-user"));
    h.authenticate(false).unwrap();
    h.acct_mgmt(false).unwrap();
    h.setcred(CredAction::Establish).unwrap();
    h.putenv("XDG_SESSION_TYPE", "wayland").unwrap();
    h.putenv("XDG_VTNR", "9").unwrap();
    assert!(h.putenv("BAD=NAME", "x").is_err());
    h.open_session().unwrap();
    let env = h.env();
    assert!(env.contains(&("XDG_SESSION_TYPE".into(), "wayland".into())));
    assert!(env.contains(&("XDG_VTNR".into(), "9".into())));
    h.close_session().unwrap();
    h.setcred(CredAction::Delete).unwrap();
}

#[test]
fn permit_asks_for_the_user_name() {
    let dir = confdir();
    let pam = SystemPam::with_confdir(dir.path());
    let (c, log) = conv(&["pinkstar-test-user"]);
    let mut h = pam.start("permit", None, c).unwrap();
    let user = flow::authenticate(h.as_mut(), FlowOptions::login(), &mut || {}).unwrap();
    assert_eq!(user, "pinkstar-test-user");
    let log = log.0.lock().unwrap();
    assert_eq!(log.len(), 1);
    assert!(log[0].starts_with("prompt(true):"));
}

#[test]
fn deny_service_fails() {
    let dir = confdir();
    let pam = SystemPam::with_confdir(dir.path());
    let (c, _) = conv(&[]);
    let mut h = pam.start("deny", Some("pinkstar-test-user"), c).unwrap();
    let e = h.authenticate(false).unwrap_err();
    assert_eq!(e.kind, PamErrorKind::AuthErr);
    assert!(!e.message.is_empty());
    let (c, _) = conv(&[]);
    let mut h = pam.start("deny", Some("pinkstar-test-user"), c).unwrap();
    let f = flow::authenticate(h.as_mut(), FlowOptions::login(), &mut || {}).unwrap_err();
    assert_eq!(f.reason, FailureReason::BadCredentials);
}

#[test]
fn info_messages_reach_the_conversation() {
    let dir = confdir();
    let pam = SystemPam::with_confdir(dir.path());
    let (c, log) = conv(&[]);
    let mut h = pam.start("echo", Some("pinkstar-test-user"), c).unwrap();
    h.authenticate(false).unwrap();
    let log = log.0.lock().unwrap();
    assert_eq!(log.as_slice(), ["info:Welcome pinkstar-test-user"]);
}

#[test]
fn hidden_prompt_answer_reaches_module() {
    if grep().is_none() {
        return;
    }
    let dir = confdir();
    let pam = SystemPam::with_confdir(dir.path());
    let (c, log) = conv(&[TEST_SECRET]);
    let mut h = pam.start("exec", Some("pinkstar-test-user"), c).unwrap();
    h.authenticate(false).unwrap();
    assert!(log.0.lock().unwrap()[0].starts_with("prompt(false):"));

    let (c, _) = conv(&["wrong"]);
    let mut h = pam.start("exec", Some("pinkstar-test-user"), c).unwrap();
    assert!(h.authenticate(false).is_err());

    // Cancelling at the prompt is a conversation error, not a crash.
    let (c, _) = conv(&[]);
    let mut h = pam.start("exec", Some("pinkstar-test-user"), c).unwrap();
    assert!(h.authenticate(false).is_err());
}

#[test]
fn oversized_answer_is_refused_by_the_binding() {
    if grep().is_none() {
        return;
    }
    let dir = confdir();
    let pam = SystemPam::with_confdir(dir.path());
    let long: &'static str = Box::leak("x".repeat(600).into_boxed_str());
    let (c, _) = conv(&[long]);
    let mut h = pam.start("exec", Some("pinkstar-test-user"), c).unwrap();
    assert!(h.authenticate(false).is_err());
}

#[test]
fn transaction_over_system_pam() {
    if grep().is_none() {
        return;
    }
    let dir = confdir();
    let factory = Arc::new(SystemPam::with_confdir(dir.path()));
    let mut opts = TransactionOptions::unlock("exec", "pinkstar-test-user");
    opts.setcred = None;
    let mut t = Transaction::start(factory, opts);
    match t.next_event_timeout(Duration::from_secs(10)).unwrap() {
        Some(Event::Prompt { echo: false, .. }) => {}
        other => panic!("{other:?}"),
    }
    t.answer(Secret::from(TEST_SECRET)).unwrap();
    assert_eq!(
        t.next_event_timeout(Duration::from_secs(10)).unwrap(),
        Some(Event::Finished(Ok("pinkstar-test-user".into())))
    );
}

#[test]
fn missing_service_falls_back_to_other_or_fails() {
    let dir = confdir();
    let pam = SystemPam::with_confdir(dir.path());
    let (c, _) = conv(&[]);
    // Without an "other" file in the confdir libpam refuses the transaction
    // at start or at the first call; either way nothing succeeds.
    if let Ok(mut h) = pam.start("does-not-exist", Some("pinkstar-test-user"), c) {
        assert!(h.authenticate(false).is_err());
    }
}
