// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The agent against a mock polkit authority on a private dbus-daemon,
//! with this test binary doubling as a fake `polkit-agent-helper-1`.
//!
//! The binary has its own `main` (no libtest harness): started with
//! `PINKSTAR_FAKE_HELPER` set it speaks the helper protocol, otherwise it
//! runs the tests. No real agent is registered and no real authentication
//! happens.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

use pinkstar_auth::Secret;
use pinkstar_polkit::{
    Agent, AgentConfig, AgentEvent, AuthFrontend, Bus, HelperCommand, Outcome, PromptReply,
    Subject, AGENT_PATH, AUTHORITY_NAME,
};
use zbus::{OwnedVariant, Variant};

fn fake_helper() {
    let args: Vec<String> = std::env::args().collect();
    let user = args.get(1).cloned().unwrap_or_default();
    let log_path = std::env::var_os("PINKSTAR_FAKE_HELPER_LOG").map(PathBuf::from);
    let log = |line: &str| {
        if let Some(p) = &log_path {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
            {
                let _ = writeln!(f, "{line}");
            }
        }
    };
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut cookie = String::new();
    let _ = input.read_line(&mut cookie);
    log(&format!("user={user} cookie={}", cookie.trim()));
    let mut out = std::io::stdout();
    let _ = writeln!(out, "PAM_TEXT_INFO Hello {user}");
    let _ = writeln!(out, "PAM_PROMPT_ECHO_OFF Password: ");
    let _ = out.flush();
    let mut answer = String::new();
    let result = match input.read_line(&mut answer) {
        Ok(0) | Err(_) => "eof",
        Ok(_) if answer.trim_end_matches('\n') == "right" => "ok",
        Ok(_) => "bad",
    };
    log(&format!("result={result}"));
    if result == "ok" {
        let _ = writeln!(out, "SUCCESS");
    } else {
        let _ = writeln!(out, "PAM_ERROR_MSG Sorry\\nwrong");
        let _ = writeln!(out, "FAILURE");
    }
    let _ = out.flush();
}

struct TestBus {
    child: Child,
    address: String,
    _dir: tempfile::TempDir,
}

impl TestBus {
    fn start() -> Option<Self> {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let spawned = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .arg(format!(
                "--address=unix:path={}",
                dir.path().join("bus").display()
            ))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("dbus-daemon not installed, skipping");
                return None;
            }
            Err(e) => panic!("dbus-daemon: {e}"),
        };
        let stdout = child.stdout.take().unwrap_or_else(|| panic!("stdout"));
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .unwrap_or_else(|e| panic!("address: {e}"));
        Some(Self {
            child,
            address: line.trim().to_owned(),
            _dir: dir,
        })
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

type Log = Arc<Mutex<Vec<String>>>;

struct MockAuthority {
    log: Log,
}

type SubjectArg = (String, HashMap<String, OwnedVariant>);

fn session_of(subject: &SubjectArg) -> String {
    match subject.1.get("session-id").map(|v| &**v) {
        Some(Variant::Str(s)) => s.as_str().to_owned(),
        _ => String::new(),
    }
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl MockAuthority {
    fn register_authentication_agent_with_options(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        subject: SubjectArg,
        locale: String,
        object_path: zbus::OwnedObjectPath,
        _options: HashMap<String, OwnedVariant>,
    ) {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        self.log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!(
                "register {} {} {} {sender}",
                session_of(&subject),
                locale,
                object_path.as_str()
            ));
    }

    fn unregister_authentication_agent(
        &self,
        subject: SubjectArg,
        object_path: zbus::OwnedObjectPath,
    ) {
        self.log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!(
                "unregister {} {}",
                session_of(&subject),
                object_path.as_str()
            ));
    }
}

/// How the test dialog answers prompts.
struct ScriptedFrontend {
    answers: Mutex<Vec<&'static str>>,
    events: Mutex<Vec<String>>,
    held: Mutex<Vec<PromptReply>>,
    prompted: Mutex<mpsc::Sender<()>>,
}

impl AuthFrontend for ScriptedFrontend {
    fn event(&self, event: AgentEvent) {
        let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        events.push(format!("{event:?}"));
        drop(events);
        match event {
            AgentEvent::Begin { request, reply, .. } => reply.select(request.default_identity),
            AgentEvent::Prompt { reply, prompt, .. } => {
                assert!(!prompt.echo);
                let next = {
                    let mut a = self.answers.lock().unwrap_or_else(|e| e.into_inner());
                    (!a.is_empty()).then(|| a.remove(0))
                };
                match next {
                    Some(answer) => reply.answer(Secret::from(answer)),
                    None => self
                        .held
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(reply),
                }
                let _ = self
                    .prompted
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .send(());
            }
            _ => {}
        }
    }
}

struct Fixture {
    bus: TestBus,
    authority: zbus::Connection,
    log: Log,
    helper_log: PathBuf,
    _dir: tempfile::TempDir,
}

fn fixture() -> Option<Fixture> {
    let bus = TestBus::start()?;
    let log: Log = Arc::default();
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let authority = zbus::block_on(async {
        zbus::conn::Builder::address(bus.address.as_str())
            .name(AUTHORITY_NAME)
            .serve_at(
                "/org/freedesktop/PolicyKit1/Authority",
                MockAuthority { log: log.clone() },
            )
            .build()
            .await
            .unwrap_or_else(|e| panic!("authority: {e}"))
    });
    Some(Fixture {
        helper_log: dir.path().join("helper.log"),
        bus,
        authority,
        log,
        _dir: dir,
    })
}

fn helper(f: &Fixture) -> HelperCommand {
    HelperCommand {
        program: std::env::current_exe().unwrap_or_else(|e| panic!("{e}")),
        env: vec![
            ("PINKSTAR_FAKE_HELPER".into(), "1".into()),
            (
                "PINKSTAR_FAKE_HELPER_LOG".into(),
                f.helper_log.clone().into(),
            ),
        ],
    }
}

fn frontend(answers: Vec<&'static str>) -> (Arc<ScriptedFrontend>, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    (
        Arc::new(ScriptedFrontend {
            answers: Mutex::new(answers),
            events: Mutex::default(),
            held: Mutex::default(),
            prompted: Mutex::new(tx),
        }),
        rx,
    )
}

fn start(f: &Fixture, fe: Option<Arc<ScriptedFrontend>>) -> Agent {
    Agent::start(AgentConfig {
        bus: Bus::Address(f.bus.address.clone()),
        subject: Some(Subject::Session("t7".into())),
        locale: Some("de_DE.UTF-8".into()),
        frontend: fe.map(|f| f as Arc<dyn AuthFrontend>),
        helper: Some(helper(f)),
        identities: None,
    })
    .unwrap_or_else(|e| panic!("agent: {e}"))
}

fn agent_name(f: &Fixture) -> String {
    let log = f.log.lock().unwrap_or_else(|e| e.into_inner());
    log.iter()
        .find_map(|l| l.strip_prefix("register "))
        .and_then(|l| l.split(' ').nth(3))
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("agent not registered: {log:?}"))
}

fn begin(conn: &zbus::Connection, dest: &str, cookie: &str) -> Result<(), String> {
    let uid = rustix::process::getuid().as_raw();
    let identities = vec![(
        "unix-user".to_owned(),
        HashMap::from([(
            "uid".to_owned(),
            OwnedVariant::try_from(Variant::from(uid)).unwrap_or_else(|e| panic!("{e}")),
        )]),
    )];
    let details = HashMap::from([("program".to_owned(), "/usr/bin/true".to_owned())]);
    zbus::block_on(async {
        conn.call_method(
            Some(dest),
            AGENT_PATH,
            Some("org.freedesktop.PolicyKit1.AuthenticationAgent"),
            "BeginAuthentication",
            &(
                "org.example.do-it",
                "Authentication is needed",
                "dialog-password",
                details,
                cookie,
                identities,
            ),
        )
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
}

fn read_log(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

fn registers_and_authenticates() {
    let Some(f) = fixture() else { return };
    let (fe, _prompted) = frontend(vec!["right"]);
    let agent = start(&f, Some(fe.clone()));
    assert_eq!(agent.session_id(), "t7");
    let name = agent_name(&f);
    assert!(f.log.lock().unwrap_or_else(|e| e.into_inner())[0]
        .starts_with(&format!("register t7 de_DE.UTF-8 {AGENT_PATH}")));
    assert_eq!(begin(&f.authority, &name, "cookie-1"), Ok(()));
    let log = read_log(&f.helper_log);
    assert!(log.contains("cookie=cookie-1"), "{log}");
    assert!(log.contains("result=ok"), "{log}");
    assert!(
        !log.contains("right"),
        "the password must not appear anywhere: {log}"
    );
    let events = fe.events.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert!(events[0].starts_with("Begin("), "{events:?}");
    assert!(
        events
            .iter()
            .any(|e| e.starts_with("Info(") && e.contains("Hello")),
        "{events:?}"
    );
    assert!(
        events.iter().any(|e| e.contains("Password: ")),
        "{events:?}"
    );
    assert!(
        events
            .last()
            .is_some_and(|e| e.contains(&format!("{:?}", Outcome::Success))),
        "{events:?}"
    );
    assert_eq!(agent.running(), 0);
    drop(agent);
    let log = f.log.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert!(
        log.iter()
            .any(|l| l == &format!("unregister t7 {AGENT_PATH}")),
        "{log:?}"
    );
}

fn wrong_then_right() {
    let Some(f) = fixture() else { return };
    let (fe, _prompted) = frontend(vec!["wrong", "right"]);
    let _agent = start(&f, Some(fe.clone()));
    let name = agent_name(&f);
    assert_eq!(begin(&f.authority, &name, "cookie-2"), Ok(()));
    let events = fe.events.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert!(
        events.iter().any(|e| e.contains("Sorry\\nwrong")),
        "{events:?}"
    );
    assert!(events.iter().any(|e| e.starts_with("Retry(")), "{events:?}");
    let log = read_log(&f.helper_log);
    assert_eq!(log.matches("result=").count(), 2, "{log}");
}

fn cancel_from_polkit() {
    let Some(f) = fixture() else { return };
    let (fe, prompted) = frontend(Vec::new());
    let _agent = start(&f, Some(fe.clone()));
    let name = agent_name(&f);
    let conn = f.authority.clone();
    let (tx, rx) = mpsc::channel();
    let n = name.clone();
    std::thread::spawn(move || {
        let _ = tx.send(begin(&conn, &n, "cookie-3"));
    });
    prompted
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|e| panic!("no prompt: {e}"));
    zbus::block_on(async {
        f.authority
            .call_method(
                Some(name.as_str()),
                AGENT_PATH,
                Some("org.freedesktop.PolicyKit1.AuthenticationAgent"),
                "CancelAuthentication",
                &("cookie-3",),
            )
            .await
            .unwrap_or_else(|e| panic!("cancel: {e}"));
    });
    let result = rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|e| panic!("no answer: {e}"));
    let err = result.err().unwrap_or_default();
    assert!(
        err.contains("org.freedesktop.PolicyKit1.Error.Cancelled"),
        "{err}"
    );
    // The helper saw its input closed instead of an answer.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !read_log(&f.helper_log).contains("result=") && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let log = read_log(&f.helper_log);
    assert!(
        log.contains("result=eof") || !log.contains("result="),
        "{log}"
    );
}

fn without_frontend_cancels() {
    let Some(f) = fixture() else { return };
    let _agent = start(&f, None);
    let name = agent_name(&f);
    let err = begin(&f.authority, &name, "cookie-4")
        .err()
        .unwrap_or_default();
    assert!(
        err.contains("org.freedesktop.PolicyKit1.Error.Cancelled"),
        "{err}"
    );
    assert!(read_log(&f.helper_log).is_empty());
}

fn only_the_authority_may_ask() {
    let Some(f) = fixture() else { return };
    let (fe, _prompted) = frontend(vec!["right"]);
    let _agent = start(&f, Some(fe.clone()));
    let name = agent_name(&f);
    let stranger = zbus::block_on(async {
        zbus::conn::Builder::address(f.bus.address.as_str())
            .build()
            .await
            .unwrap_or_else(|e| panic!("{e}"))
    });
    let err = begin(&stranger, &name, "cookie-5")
        .err()
        .unwrap_or_default();
    assert!(err.contains("NotAuthorized"), "{err}");
    assert!(fe
        .events
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty());
}

fn main() {
    if std::env::var_os("PINKSTAR_FAKE_HELPER").is_some() {
        fake_helper();
        return;
    }
    let tests: [(&str, fn()); 5] = [
        ("registers_and_authenticates", registers_and_authenticates),
        ("wrong_then_right", wrong_then_right),
        ("cancel_from_polkit", cancel_from_polkit),
        ("without_frontend_cancels", without_frontend_cancels),
        ("only_the_authority_may_ask", only_the_authority_may_ask),
    ];
    let filter: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .collect();
    let mut failed = Vec::new();
    for (name, test) in tests {
        if !filter.is_empty() && !filter.iter().any(|f| name.contains(f.as_str())) {
            continue;
        }
        match std::panic::catch_unwind(test) {
            Ok(()) => println!("test {name} ... ok"),
            Err(_) => {
                println!("test {name} ... FAILED");
                failed.push(name);
            }
        }
    }
    if failed.is_empty() {
        println!("test result: ok");
    } else {
        println!("test result: FAILED {failed:?}");
        std::process::exit(1);
    }
}
