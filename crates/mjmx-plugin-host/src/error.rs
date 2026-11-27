//! Why the plugin host could not start or answer.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// A plugin host failure.
#[derive(Debug)]
pub enum HostError {
    /// The named config file does not exist.
    ConfigNotFound(PathBuf),
    /// No JavaScript runtime at the given path, or the runtime is not on `PATH`.
    RuntimeNotFound(PathBuf),
    /// The runtime could not be started, or its script not written.
    Spawn(io::Error),
    /// The host sent something that breaks the protocol.
    Protocol(String),
    /// The host did not answer within the configured timeout.
    Timeout,
    /// The host process is gone, with its exit status when known.
    Exited(Option<i32>),
    /// A plugin threw while rendering.
    Plugin {
        /// The thrown error's message.
        message: String,
        /// The thrown error's stack, when it had one.
        stack: Option<String>,
        /// For a head run, which head node threw.
        node: Option<usize>,
    },
    /// The installed `mjml-core` is not a supported major version.
    UnsupportedMjmlCore(String),
    /// A plugin the host cannot run yet, or one that claims a builtin tag.
    Refused(String),
    /// The config's preprocessors are not functions: they need a `.mjmlconfig.js`.
    InvalidPreprocessors(PathBuf),
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConfigNotFound(path) => write!(f, "config not found: {}", path.display()),
            Self::RuntimeNotFound(path) => {
                write!(f, "JavaScript runtime not found: {}", path.display())
            }
            Self::Spawn(err) => write!(f, "could not start the runtime: {err}"),
            Self::Protocol(detail) => write!(f, "protocol error: {detail}"),
            Self::Timeout => write!(f, "the plugin host did not answer in time"),
            Self::Exited(Some(code)) => write!(f, "plugin host exited (status {code})"),
            Self::Exited(None) => write!(f, "plugin host exited"),
            Self::Plugin { message, .. } => write!(f, "plugin error: {message}"),
            Self::UnsupportedMjmlCore(version) => {
                write!(
                    f,
                    "unsupported mjml-core {version}; mjml 4 or 5 is required"
                )
            }
            Self::Refused(reason) => write!(f, "{reason}"),
            Self::InvalidPreprocessors(path) => write!(
                f,
                "preprocessors in {} must be functions; write them in a .mjmlconfig.js",
                path.display()
            ),
        }
    }
}

impl std::error::Error for HostError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn(err) => Some(err),
            _ => None,
        }
    }
}
