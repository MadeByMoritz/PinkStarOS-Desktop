// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! One authentication: identity choice, helper runs, prompts, retries.
//!
//! Runs on its own thread. Everything that can happen (a helper line, an
//! answer from the dialog, a cancellation from polkit) arrives on one
//! channel, so a cancellation interrupts any wait. Lines and answers carry
//! the number of the helper run they belong to; leftovers of an earlier
//! run are ignored.

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{mpsc, Arc},
    thread,
};

use crate::{
    frontend::{
        AgentEvent, AuthFrontend, AuthId, AuthRequest, IdentityReply, Msg, Outcome, Prompt,
        PromptReply,
    },
    helper::{parse_line, HelperCommand, HelperLine},
};

/// Failed attempts in a row before giving up; the dialog stays open
/// meanwhile, as in other agents.
pub(crate) const MAX_ATTEMPTS: u32 = 5;

pub(crate) struct Session {
    pub(crate) id: AuthId,
    pub(crate) request: AuthRequest,
    pub(crate) cookie: String,
    pub(crate) helper: HelperCommand,
    pub(crate) frontend: Arc<dyn AuthFrontend>,
    pub(crate) tx: mpsc::Sender<Msg>,
    pub(crate) rx: mpsc::Receiver<Msg>,
}

struct Run {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Run {
    fn stop(mut self) {
        // Closing stdin makes a waiting helper fail at once; the kill is
        // for one that hangs elsewhere. Both only touch our own child.
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn finish(mut self) {
        self.stdin.take();
        let _ = self.child.wait();
    }
}

enum Step {
    Done(Outcome),
    Retry,
    Switch(usize),
}

impl Session {
    fn emit(&self, e: AgentEvent) {
        self.frontend.event(e);
    }

    fn end(&self, outcome: Outcome) -> Outcome {
        self.emit(AgentEvent::End {
            id: self.id,
            outcome: outcome.clone(),
        });
        outcome
    }

    pub(crate) fn run(self) -> Outcome {
        if self.request.identities.is_empty() {
            return self.end(Outcome::Failed("no identity may authenticate".into()));
        }
        self.emit(AgentEvent::Begin {
            id: self.id,
            request: self.request.clone(),
            reply: IdentityReply::new(self.tx.clone()),
        });
        let mut identity = loop {
            match self.rx.recv() {
                Ok(Msg::Identity(Some(i))) if i < self.request.identities.len() => break i,
                Ok(Msg::Identity(None) | Msg::Cancel) | Err(_) => {
                    return self.end(Outcome::Cancelled)
                }
                Ok(_) => {}
            }
        };
        let mut failures = 0;
        let mut generation = 0u64;
        loop {
            generation += 1;
            match self.attempt(identity, generation) {
                Step::Done(outcome) => return self.end(outcome),
                Step::Switch(i) => identity = i,
                Step::Retry => {
                    failures += 1;
                    if failures >= MAX_ATTEMPTS {
                        return self.end(Outcome::Failed("too many failed attempts".into()));
                    }
                    self.emit(AgentEvent::Retry { id: self.id });
                }
            }
        }
    }

    fn spawn(&self, identity: usize, generation: u64) -> std::io::Result<Run> {
        let user = &self.request.identities[identity].name;
        let mut child = Command::new(&self.helper.program)
            .arg(user)
            .envs(self.helper.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take();
        if let Some(s) = stdin.as_mut() {
            s.write_all(self.cookie.as_bytes())?;
            s.write_all(b"\n")?;
            s.flush()?;
        }
        if let Some(stdout) = child.stdout.take() {
            let tx = self.tx.clone();
            thread::Builder::new()
                .name("polkit-helper-reader".into())
                .spawn(move || {
                    let mut reader = BufReader::new(stdout);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                if tx.send(Msg::Line(generation, line.clone())).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    let _ = tx.send(Msg::Eof(generation));
                })?;
        }
        Ok(Run { child, stdin })
    }

    fn attempt(&self, identity: usize, generation: u64) -> Step {
        let mut run = match self.spawn(identity, generation) {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e, program = %self.helper.program.display(), "cannot start the polkit helper");
                return Step::Done(Outcome::Failed(format!(
                    "cannot start the polkit helper: {e}"
                )));
            }
        };
        let mut prompt_seq = generation << 32;
        loop {
            let Ok(msg) = self.rx.recv() else {
                run.stop();
                return Step::Done(Outcome::Cancelled);
            };
            match msg {
                Msg::Line(g, line) if g == generation => match parse_line(&line) {
                    HelperLine::PromptHidden(text) | HelperLine::PromptVisible(text) => {
                        let echo = matches!(parse_line(&line), HelperLine::PromptVisible(_));
                        prompt_seq += 1;
                        self.emit(AgentEvent::Prompt {
                            id: self.id,
                            prompt: Prompt {
                                text,
                                echo,
                                identity,
                            },
                            reply: PromptReply::new(self.tx.clone(), prompt_seq),
                        });
                    }
                    HelperLine::Info(text) => self.emit(AgentEvent::Info { id: self.id, text }),
                    HelperLine::Error(text) => self.emit(AgentEvent::Error { id: self.id, text }),
                    HelperLine::Success => {
                        run.finish();
                        return Step::Done(Outcome::Success);
                    }
                    HelperLine::Failure => {
                        run.finish();
                        return Step::Retry;
                    }
                    HelperLine::Other(text) => tracing::debug!(%text, "unknown helper output"),
                },
                Msg::Eof(g) if g == generation => {
                    // Ended without a verdict: crashed or killed.
                    run.finish();
                    return Step::Retry;
                }
                Msg::Answer(seq, secret) if seq == prompt_seq => {
                    // The protocol is line based: a newline inside the
                    // answer would end it early and feed the rest to PAM
                    // as the next answer.
                    let ok = !secret.expose().contains(&b'\n');
                    let written = ok
                        && run.stdin.as_mut().is_some_and(|s| {
                            s.write_all(secret.expose()).is_ok()
                                && s.write_all(b"\n").is_ok()
                                && s.flush().is_ok()
                        });
                    drop(secret);
                    if !written {
                        run.stop();
                        return Step::Retry;
                    }
                }
                Msg::Switch(i) if i < self.request.identities.len() => {
                    run.stop();
                    return Step::Switch(i);
                }
                Msg::Cancel => {
                    run.stop();
                    return Step::Done(Outcome::Cancelled);
                }
                Msg::Dropped(seq) if seq == prompt_seq => {
                    run.stop();
                    return Step::Done(Outcome::Cancelled);
                }
                // Stale lines, answers of earlier prompts, a repeated
                // identity choice.
                _ => {}
            }
        }
    }
}
