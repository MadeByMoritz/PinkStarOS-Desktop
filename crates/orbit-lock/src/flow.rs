// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The login conversation as the card shows it, without any drawing.
//!
//! [`Flow`] takes what the user does (pick a user, submit a field, go
//! back) and what the authentication backend reports ([`Reply`], the
//! messages of the greeter protocol, which the lock screen produces from
//! its in-process transaction with `Reply::from_event`), and answers with
//! [`Command`]s for the backend. Greeter and lock screen share it, so both
//! behave the same.

use std::path::PathBuf;

use orbit_auth::protocol::{Reply, UserEntry};
use orbit_auth::{FailureReason, Secret};

use crate::messages::{self, failure_text, pam_message, prompt_label};

/// Who uses the flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The login screen: several users, a session is started afterwards.
    Greeter,
    /// The lock screen: one user, unlocking afterwards.
    Lock,
}

/// A user tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    /// Login name.
    pub name: String,
    /// Real name or the login name.
    pub display_name: String,
    /// Profile picture chosen by the user.
    pub icon: Option<PathBuf>,
    /// Name of the default avatar (`orbit_auth::users::AVATARS`).
    pub avatar: String,
}

impl From<UserEntry> for User {
    fn from(u: UserEntry) -> Self {
        Self {
            name: u.name,
            display_name: u.display_name,
            icon: u.icon.map(PathBuf::from),
            avatar: u.avatar,
        }
    }
}

/// What the backend has to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// Start authenticating this user; drops a running attempt.
    Begin(String),
    /// Answer the open prompt.
    Answer(Secret),
    /// Abort the running attempt.
    Cancel,
    /// Greeter: start the session the user picked.
    StartSession,
    /// Lock screen: end the lock.
    Unlock,
}

/// Where the card is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// The user tiles.
    ChooseUser,
    /// The backend works (starting, checking an answer, serving the delay
    /// after a wrong password): the field is locked.
    Waiting,
    /// A question is open.
    Prompt {
        /// Label above the field, in German.
        label: String,
        /// Show what is typed (user names); hidden for passwords.
        echo: bool,
    },
    /// The attempt could not go on by itself; Enter starts a new one.
    Retry,
    /// Authenticated: the session starts or the screen unlocks.
    Done,
}

/// A line of text under the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Info(String),
    Error(String),
}

/// See the module documentation.
#[derive(Debug)]
pub struct Flow {
    mode: Mode,
    users: Vec<User>,
    selected: Option<usize>,
    stage: Stage,
    notice: Option<Notice>,
    expired: bool,
    /// An answer went out in the running attempt; only then is a failure
    /// worth an automatic new attempt (no tight loop on modules that fail
    /// without asking).
    answered: bool,
    shake: bool,
}

impl Flow {
    pub fn new(mode: Mode, users: Vec<User>) -> Self {
        Self {
            mode,
            users,
            selected: None,
            stage: Stage::ChooseUser,
            notice: None,
            expired: false,
            answered: false,
            shake: false,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn users(&self) -> &[User] {
        &self.users
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn selected_user(&self) -> Option<&User> {
        self.selected.and_then(|i| self.users.get(i))
    }

    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// A changed expired password is being set.
    pub fn expired(&self) -> bool {
        self.expired
    }

    /// The card should shake once (a wrong password); reading resets it.
    pub fn take_shake(&mut self) -> bool {
        std::mem::take(&mut self.shake)
    }

    /// The first commands: with exactly one user (always on the lock
    /// screen) the attempt starts right away.
    pub fn start(&mut self) -> Vec<Command> {
        if self.users.len() == 1 {
            self.select(0)
        } else {
            Vec::new()
        }
    }

    /// Replace the user list (the greeter gets it after start).
    pub fn set_users(&mut self, users: Vec<User>) -> Vec<Command> {
        let kept = self
            .selected_user()
            .and_then(|u| users.iter().position(|n| n.name == u.name));
        self.users = users;
        match kept {
            Some(i) => {
                self.selected = Some(i);
                Vec::new()
            }
            None => {
                self.selected = None;
                self.stage = Stage::ChooseUser;
                self.start()
            }
        }
    }

    /// Pick a user and start authenticating.
    pub fn select(&mut self, index: usize) -> Vec<Command> {
        let Some(user) = self.users.get(index) else {
            return Vec::new();
        };
        if self.selected == Some(index) && self.stage != Stage::ChooseUser {
            return Vec::new();
        }
        let name = user.name.clone();
        self.selected = Some(index);
        self.notice = None;
        self.begin(name)
    }

    fn begin(&mut self, name: String) -> Vec<Command> {
        self.stage = Stage::Waiting;
        self.expired = false;
        self.answered = false;
        vec![Command::Begin(name)]
    }

    /// Going back to the tiles is possible on the login screen with more
    /// than one user.
    pub fn can_go_back(&self) -> bool {
        self.mode == Mode::Greeter
            && self.users.len() > 1
            && !matches!(self.stage, Stage::ChooseUser | Stage::Done)
    }

    pub fn back(&mut self) -> Vec<Command> {
        if !self.can_go_back() {
            return Vec::new();
        }
        let running = matches!(self.stage, Stage::Waiting | Stage::Prompt { .. });
        self.stage = Stage::ChooseUser;
        self.notice = None;
        self.expired = false;
        if running {
            vec![Command::Cancel]
        } else {
            Vec::new()
        }
    }

    /// Enter in the field: answer the prompt, or start again after a
    /// failure that needs the user. The secret is dropped (wiped) when
    /// there is nothing to answer.
    pub fn submit(&mut self, secret: Secret) -> Vec<Command> {
        match self.stage {
            Stage::Prompt { .. } => {
                self.stage = Stage::Waiting;
                self.answered = true;
                if matches!(self.notice, Some(Notice::Error(_))) {
                    self.notice = None;
                }
                vec![Command::Answer(secret)]
            }
            Stage::Retry => match self.selected_user() {
                Some(u) => {
                    let name = u.name.clone();
                    self.notice = None;
                    self.begin(name)
                }
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The finger was the right one: the lock screen needs no password.
    pub fn finger_matched(&mut self) -> Vec<Command> {
        if self.mode != Mode::Lock || self.stage == Stage::Done {
            return Vec::new();
        }
        self.stage = Stage::Done;
        self.notice = None;
        self.expired = false;
        vec![Command::Cancel, Command::Unlock]
    }

    /// A message from the backend.
    pub fn on_reply(&mut self, reply: Reply) -> Vec<Command> {
        if matches!(self.stage, Stage::ChooseUser) && !matches!(reply, Reply::Users { .. }) {
            // Late messages of an attempt the user left.
            return Vec::new();
        }
        match reply {
            Reply::Prompt { echo, text } => {
                self.stage = Stage::Prompt {
                    label: prompt_label(&text),
                    echo,
                };
                Vec::new()
            }
            Reply::Info { text } => {
                self.notice = Some(Notice::Info(pam_message(&text)));
                Vec::new()
            }
            Reply::Error { text } => {
                self.notice = Some(Notice::Error(pam_message(&text)));
                Vec::new()
            }
            Reply::PasswordExpired => {
                self.expired = true;
                self.notice = Some(Notice::Info(messages::EXPIRED.into()));
                Vec::new()
            }
            Reply::AuthSucceeded { .. } => {
                self.stage = Stage::Done;
                self.notice = None;
                self.expired = false;
                vec![match self.mode {
                    Mode::Greeter => Command::StartSession,
                    Mode::Lock => Command::Unlock,
                }]
            }
            Reply::AuthFailed { reason, .. } => self.failed(reason),
            Reply::SessionStarting => {
                self.stage = Stage::Done;
                self.notice = Some(Notice::Info(messages::SESSION_STARTING.into()));
                Vec::new()
            }
            Reply::Failed { error } => {
                tracing::warn!(%error, "the login service refused a request");
                self.notice = Some(Notice::Error(messages::REFUSED.into()));
                self.stage = Stage::Retry;
                Vec::new()
            }
            Reply::Hello { .. } | Reply::Users { .. } | Reply::Sessions { .. } | Reply::Ok => {
                Vec::new()
            }
        }
    }

    fn failed(&mut self, reason: FailureReason) -> Vec<Command> {
        if reason == FailureReason::Cancelled {
            // Only the user cancels, by going back or choosing someone else.
            return Vec::new();
        }
        self.notice = Some(Notice::Error(failure_text(reason).to_owned()));
        self.shake = matches!(
            reason,
            FailureReason::BadCredentials | FailureReason::PasswordChangeFailed
        );
        self.expired = false;
        let again = self.answered
            && matches!(
                reason,
                FailureReason::BadCredentials | FailureReason::PasswordChangeFailed
            );
        match self.selected_user() {
            Some(u) if again => {
                let name = u.name.clone();
                self.begin(name)
            }
            _ => {
                self.stage = Stage::Retry;
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn user(name: &str) -> User {
        User {
            name: name.into(),
            display_name: name.to_uppercase(),
            icon: None,
            avatar: "star".into(),
        }
    }

    fn prompt(text: &str) -> Reply {
        Reply::Prompt {
            echo: false,
            text: text.into(),
        }
    }

    fn failed(reason: FailureReason) -> Reply {
        Reply::AuthFailed {
            reason,
            message: String::new(),
        }
    }

    #[test]
    fn a_single_user_starts_at_once() {
        let mut f = Flow::new(Mode::Lock, vec![user("alice")]);
        assert_eq!(f.start(), vec![Command::Begin("alice".into())]);
        assert_eq!(f.stage(), &Stage::Waiting);
        assert!(!f.can_go_back());
    }

    #[test]
    fn several_users_wait_for_a_choice() {
        let mut f = Flow::new(Mode::Greeter, vec![user("alice"), user("bob")]);
        assert!(f.start().is_empty());
        assert_eq!(f.stage(), &Stage::ChooseUser);
        assert_eq!(f.select(1), vec![Command::Begin("bob".into())]);
        assert_eq!(f.selected_user().map(|u| u.name.as_str()), Some("bob"));
        assert!(f.select(1).is_empty(), "choosing the same user twice");
        assert!(f.select(7).is_empty());
    }

    #[test]
    fn wrong_then_right_password() {
        let mut f = Flow::new(Mode::Greeter, vec![user("alice"), user("bob")]);
        f.select(0);
        f.on_reply(prompt("Password: "));
        assert_eq!(
            f.stage(),
            &Stage::Prompt {
                label: "Passwort".into(),
                echo: false
            }
        );
        let cmds = f.submit(Secret::from("wrong"));
        assert!(matches!(cmds.as_slice(), [Command::Answer(_)]));
        assert_eq!(f.stage(), &Stage::Waiting, "locked while PAM checks");
        assert!(f.submit(Secret::from("again")).is_empty());
        let cmds = f.on_reply(failed(FailureReason::BadCredentials));
        assert_eq!(cmds, vec![Command::Begin("alice".into())]);
        assert!(f.take_shake());
        assert!(!f.take_shake());
        assert!(matches!(f.notice(), Some(Notice::Error(_))));
        assert_eq!(f.stage(), &Stage::Waiting, "locked until the next prompt");
        f.on_reply(prompt("Password: "));
        assert!(matches!(f.notice(), Some(Notice::Error(_))), "still shown");
        f.submit(Secret::from("alice"));
        assert_eq!(f.notice(), None, "errors go with the next answer");
        let cmds = f.on_reply(Reply::AuthSucceeded {
            user: "alice".into(),
        });
        assert_eq!(cmds, vec![Command::StartSession]);
        assert_eq!(f.stage(), &Stage::Done);
        f.on_reply(Reply::SessionStarting);
        assert!(matches!(f.notice(), Some(Notice::Info(_))));
    }

    #[test]
    fn the_lock_screen_unlocks() {
        let mut f = Flow::new(Mode::Lock, vec![user("alice")]);
        f.start();
        f.on_reply(prompt("Password: "));
        f.submit(Secret::from("alice"));
        let cmds = f.on_reply(Reply::AuthSucceeded {
            user: "alice".into(),
        });
        assert_eq!(cmds, vec![Command::Unlock]);
    }

    #[test]
    fn expired_password_steps() {
        let mut f = Flow::new(Mode::Greeter, vec![user("bob")]);
        f.start();
        f.on_reply(prompt("Password: "));
        f.submit(Secret::from("bob"));
        f.on_reply(Reply::PasswordExpired);
        assert!(f.expired());
        f.on_reply(Reply::Info {
            text: "You are required to change your password immediately (administrator enforced)."
                .into(),
        });
        f.on_reply(prompt("New password: "));
        assert_eq!(
            f.stage(),
            &Stage::Prompt {
                label: "Neues Passwort".into(),
                echo: false
            }
        );
        f.submit(Secret::from("neu"));
        assert!(
            matches!(f.notice(), Some(Notice::Info(_))),
            "the hint stays during the steps"
        );
        f.on_reply(prompt("Retype new password: "));
        assert_eq!(
            f.stage(),
            &Stage::Prompt {
                label: "Neues Passwort wiederholen".into(),
                echo: false
            }
        );
        f.submit(Secret::from("anders"));
        f.on_reply(Reply::Error {
            text: "Sorry, passwords do not match.".into(),
        });
        let cmds = f.on_reply(failed(FailureReason::PasswordChangeFailed));
        assert_eq!(cmds, vec![Command::Begin("bob".into())]);
        assert!(!f.expired());
    }

    #[test]
    fn failures_without_an_answer_need_the_user() {
        let mut f = Flow::new(Mode::Lock, vec![user("alice")]);
        f.start();
        let cmds = f.on_reply(failed(FailureReason::BadCredentials));
        assert!(cmds.is_empty(), "no loop when PAM never asked");
        assert_eq!(f.stage(), &Stage::Retry);
        assert_eq!(
            f.submit(Secret::new()),
            vec![Command::Begin("alice".into())]
        );
        let cmds = f.on_reply(failed(FailureReason::ServiceUnavailable));
        assert!(cmds.is_empty());
        assert!(!f.take_shake(), "no shake for a broken service");
    }

    #[test]
    fn going_back_cancels() {
        let mut f = Flow::new(Mode::Greeter, vec![user("alice"), user("bob")]);
        f.select(0);
        f.on_reply(prompt("Password: "));
        assert!(f.can_go_back());
        assert_eq!(f.back(), vec![Command::Cancel]);
        assert_eq!(f.stage(), &Stage::ChooseUser);
        assert!(f.on_reply(prompt("Password: ")).is_empty(), "late prompt");
        assert_eq!(f.stage(), &Stage::ChooseUser);
        assert!(f.on_reply(failed(FailureReason::Cancelled)).is_empty());
        assert!(f.back().is_empty());
    }

    #[test]
    fn refused_requests_wait_for_the_user() {
        let mut f = Flow::new(Mode::Greeter, vec![user("alice")]);
        f.start();
        f.on_reply(Reply::Failed {
            error: "a session is starting".into(),
        });
        assert_eq!(f.stage(), &Stage::Retry);
        assert!(matches!(f.notice(), Some(Notice::Error(_))));
    }

    #[test]
    fn a_new_user_list_keeps_the_choice() {
        let mut f = Flow::new(Mode::Greeter, vec![user("alice"), user("bob")]);
        f.select(1);
        assert!(f.set_users(vec![user("bob"), user("carol")]).is_empty());
        assert_eq!(f.selected(), Some(0));
        let cmds = f.set_users(vec![user("dave")]);
        assert_eq!(cmds, vec![Command::Begin("dave".into())]);
    }

    #[test]
    fn echo_prompts_show_the_text() {
        let mut f = Flow::new(Mode::Greeter, vec![user("alice")]);
        f.start();
        f.on_reply(Reply::Prompt {
            echo: true,
            text: "login:".into(),
        });
        assert_eq!(
            f.stage(),
            &Stage::Prompt {
                label: "Benutzername".into(),
                echo: true
            }
        );
    }

    #[test]
    fn a_finger_unlocks_only_the_lock_screen_and_only_once() {
        let user = |name: &str| User {
            name: name.into(),
            display_name: name.into(),
            icon: None,
            avatar: "cat".into(),
        };
        let mut lock = Flow::new(Mode::Lock, vec![user("kim")]);
        lock.start();
        assert_eq!(lock.finger_matched(), [Command::Cancel, Command::Unlock]);
        assert_eq!(lock.stage(), &Stage::Done);
        assert!(lock.finger_matched().is_empty());
        let mut greeter = Flow::new(Mode::Greeter, vec![user("kim")]);
        greeter.start();
        assert!(greeter.finger_matched().is_empty());
    }
}
