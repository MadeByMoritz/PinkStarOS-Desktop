// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The authentications polkit waits for, in the order they came. One is
//! shown at a time; answers go back through the replies of the agent.

use pinkstar_i18n::tr;
use std::collections::VecDeque;

use pinkstar_auth::Secret;
use pinkstar_polkit::{AgentEvent, AuthId, AuthRequest, PromptReply};

/// Longest text of a request shown; they come from other programs.
const TEXT_MAX: usize = 300;

/// What PAM said last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    Info(String),
    Error(String),
}

struct Pending {
    id: AuthId,
    request: AuthRequest,
    identity: usize,
    /// The question waiting for an answer.
    question: Option<(String, bool, PromptReply)>,
    note: Option<Note>,
}

/// What the dialog shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub id: AuthId,
    pub message: String,
    pub icon: String,
    /// What runs with the rights, or the action when that is unknown.
    pub detail: String,
    pub users: Vec<String>,
    pub user: usize,
    /// Question of PAM and whether typing is shown; `None` while it checks.
    pub question: Option<(String, bool)>,
    pub note: Option<Note>,
}

#[derive(Default)]
pub struct Model {
    queue: VecDeque<Pending>,
}

/// One line without control characters, not longer than fits.
fn clean(text: &str) -> String {
    let mut out: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(TEXT_MAX)
        .collect();
    if text.chars().count() > TEXT_MAX {
        out.push('…');
    }
    out.trim().to_owned()
}

fn detail(r: &AuthRequest) -> String {
    // pkexec tells the command line, others at most the program.
    ["command_line", "program"]
        .iter()
        .find_map(|k| r.details.get(*k))
        .map(|t| clean(t))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| clean(&r.action_id))
}

impl Model {
    fn find(&mut self, id: AuthId) -> Option<&mut Pending> {
        self.queue.iter_mut().find(|p| p.id == id)
    }

    /// Takes an event of the agent.
    pub fn event(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::Begin { id, request, reply } => {
                let identity = request.default_identity;
                // The question comes at once; the dialog can still change
                // who answers it.
                reply.select(identity);
                self.queue.push_back(Pending {
                    id,
                    request,
                    identity,
                    question: None,
                    note: None,
                });
            }
            AgentEvent::Prompt { id, prompt, reply } => {
                if let Some(p) = self.find(id) {
                    p.identity = prompt.identity;
                    p.question = Some((clean(&prompt.text), prompt.echo, reply));
                }
            }
            AgentEvent::Info { id, text } => {
                if let Some(p) = self.find(id) {
                    p.note = Some(Note::Info(clean(&text)));
                }
            }
            AgentEvent::Error { id, text } => {
                if let Some(p) = self.find(id) {
                    p.note = Some(Note::Error(clean(&text)));
                }
            }
            AgentEvent::Retry { id } => {
                if let Some(p) = self.find(id) {
                    p.question = None;
                    p.note = Some(Note::Error(tr("Das Passwort stimmt nicht.").into()));
                }
            }
            AgentEvent::End { id, .. } => self.queue.retain(|p| p.id != id),
        }
    }

    /// The authentication to show.
    pub fn view(&self) -> Option<View> {
        let p = self.queue.front()?;
        Some(View {
            id: p.id,
            message: clean(&p.request.message),
            icon: p.request.icon_name.clone(),
            detail: detail(&p.request),
            users: p
                .request
                .identities
                .iter()
                .map(|i| clean(i.display_name()))
                .collect(),
            user: p.identity,
            question: p.question.as_ref().map(|(t, echo, _)| (t.clone(), *echo)),
            note: p.note.clone(),
        })
    }

    pub fn answer(&mut self, secret: Secret) {
        if let Some(p) = self.queue.front_mut() {
            if let Some((_, _, reply)) = p.question.take() {
                p.note = None;
                reply.answer(secret);
            }
        }
    }

    /// Someone else types the password.
    pub fn switch(&mut self, user: usize) {
        if let Some(p) = self.queue.front_mut() {
            if user == p.identity || user >= p.request.identities.len() {
                return;
            }
            if let Some((_, _, reply)) = p.question.take() {
                p.identity = user;
                p.note = None;
                reply.switch_identity(user);
            }
        }
    }

    /// The user wants none of it. While PAM checks an answer there is
    /// nothing to take back; false then.
    pub fn cancel(&mut self) -> bool {
        let question = self.queue.front_mut().and_then(|p| p.question.take());
        match question {
            Some((_, _, reply)) => {
                reply.cancel();
                self.queue.pop_front();
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_text_stays_on_its_line() {
        assert_eq!(clean(" a\nb\u{1b}[31m "), "a b [31m");
        let long = clean(&"x".repeat(1000));
        assert_eq!(long.chars().count(), TEXT_MAX + 1);
    }

    #[test]
    fn the_command_says_more_than_the_action() {
        let mut r = AuthRequest {
            action_id: "org.freedesktop.policykit.exec".into(),
            message: String::new(),
            icon_name: String::new(),
            details: Default::default(),
            identities: Vec::new(),
            default_identity: 0,
        };
        assert_eq!(detail(&r), "org.freedesktop.policykit.exec");
        r.details.insert("program".into(), "/usr/bin/id".into());
        assert_eq!(detail(&r), "/usr/bin/id");
        r.details
            .insert("command_line".into(), "/usr/bin/id -u".into());
        assert_eq!(detail(&r), "/usr/bin/id -u");
    }
}
