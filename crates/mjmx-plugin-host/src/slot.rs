//! A plugin host kept across many renders, as `--watch` and `mjmx dev` need: started
//! on first use, restarted when asked, after a failed start, or once the host died.

use std::path::Path;

use crate::{HostConfig, HostHandle};

/// When [`HostSlot::prepare`] starts a new host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    /// Start if never started, after a failed start, or when the host died.
    IfNeeded,
    /// Always start a new host (the config changed).
    Now,
    /// Only start if never started; otherwise report the current state. For a
    /// caller that must not retry a failed start on every request.
    Never,
}

#[derive(Debug)]
enum State {
    NotStarted,
    /// No config, or the config loads nothing to run.
    Absent,
    Running(HostHandle),
    /// The last start failed, with its message.
    Failed(String),
}

/// A host that lives across renders.
#[derive(Debug)]
pub struct HostSlot {
    config: Option<HostConfig>,
    state: State,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<HostSlot>();
};

impl HostSlot {
    /// A slot for `config`; `None` means no plugins, so every render goes without.
    #[must_use]
    pub fn new(config: Option<HostConfig>) -> Self {
        Self {
            config,
            state: State::NotStarted,
        }
    }

    /// Forget the current host (its process exits), so the next `prepare` starts a
    /// fresh one. For recovering after a panic left the slot in an unknown state.
    pub fn reset(&mut self) {
        self.state = State::NotStarted;
    }

    /// The config this slot starts hosts from, if any.
    #[must_use]
    pub fn config_path(&self) -> Option<&Path> {
        self.config.as_ref().map(|config| config.config.as_path())
    }

    /// The host to render with, starting one as `restart` says.
    ///
    /// # Errors
    ///
    /// The start failure, as `plugin host: <error>`; kept, so a later
    /// [`Restart::Never`] reports it without retrying.
    pub fn prepare(&mut self, restart: Restart) -> Result<Option<&HostHandle>, String> {
        let start = match (&self.state, restart) {
            (State::NotStarted, _) | (_, Restart::Now) => true,
            (State::Failed(_), Restart::IfNeeded) => true,
            (State::Running(host), Restart::IfNeeded) => host.is_dead(),
            _ => false,
        };
        if start {
            // Drop the old host first, so its process is gone before the new one starts.
            self.state = State::Absent;
            self.state = match &self.config {
                None => State::Absent,
                Some(config) => match HostHandle::start(config) {
                    Ok(Some(host)) => State::Running(host),
                    Ok(None) => State::Absent,
                    Err(err) => State::Failed(format!("plugin host: {err}")),
                },
            };
        }
        match &self.state {
            State::Running(host) => Ok(Some(host)),
            State::Absent | State::NotStarted => Ok(None),
            State::Failed(message) => Err(message.clone()),
        }
    }
}
