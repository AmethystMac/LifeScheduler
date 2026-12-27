//! Something a page has asked the tray app to do, and what has become of it.

use std::path::Path;

use anyhow::Context as _;
use lifescheduler_storage::{Command, CommandOutcome, Db, send_command};
use tracing::{error, info};

/// The tray app answers within about a second. After this many, it is probably not running.
pub const SLOW_AFTER: u64 = 5;

/// What the user reads about the request.
#[derive(Debug, Clone, Copy)]
pub struct Words {
    /// While the tray app is about to answer.
    pub waiting: &'static str,
    /// Once it should have answered.
    pub slow: &'static str,
    /// What did not happen, in front of the reason.
    pub failed: &'static str,
}

/// A command that was sent to the tray app and not answered yet.
#[derive(Debug, Clone, Copy)]
struct Sent {
    id: i64,
    at: i64,
    slow: bool,
}

/// At most one command at a time.
pub struct Request {
    words: Words,
    sent: Option<Sent>,
    /// Why the last one didn't work.
    problem: Option<String>,
}

impl Request {
    pub fn new(words: Words) -> Self {
        Self {
            words,
            sent: None,
            problem: None,
        }
    }

    /// Whether a command is still waiting for its answer.
    pub fn is_waiting(&self) -> bool {
        self.sent.is_some()
    }

    /// Whether the answer should come any moment, so that it is worth looking often.
    pub fn is_answer_due(&self) -> bool {
        self.sent.is_some_and(|sent| !sent.slow)
    }

    /// Forgets why the last command didn't work.
    pub fn forget_problem(&mut self) {
        self.problem = None;
    }

    /// Asks the tray app that uses `db_file` to carry out `command`, as the user wants at `now`.
    pub fn send(&mut self, db_file: &Path, now: i64, command: &Command) {
        self.problem = None;
        let sent = send_command(db_file, now, command)
            .with_context(|| format!("writing to {}", db_file.display()));
        match sent {
            Ok(id) => {
                info!(?command, "sent to the tray app");
                self.sent = Some(Sent {
                    id,
                    at: now,
                    slow: false,
                });
            }
            Err(e) => {
                error!(?command, "could not be sent to the tray app: {e:#}");
                self.problem = Some(format!("{}: {e:#}", self.words.failed));
            }
        }
    }

    /// Looks for the answer in `db`.
    pub fn refresh(&mut self, db: &Db, now: i64) -> anyhow::Result<()> {
        let Some(sent) = &mut self.sent else {
            return Ok(());
        };
        match db.command_outcome(sent.id).context("reading the answer")? {
            CommandOutcome::Pending => sent.slow = now.abs_diff(sent.at) >= SLOW_AFTER,
            CommandOutcome::Done => self.sent = None,
            CommandOutcome::Failed(reason) => {
                self.sent = None;
                self.problem = Some(format!("{}: {reason}", self.words.failed));
            }
        }
        Ok(())
    }

    /// What the user should know right now, if anything.
    pub fn message(&self) -> Option<&str> {
        match self.sent {
            Some(Sent { slow: false, .. }) => Some(self.words.waiting),
            Some(Sent { slow: true, .. }) => Some(self.words.slow),
            None => self.problem.as_deref(),
        }
    }
}
