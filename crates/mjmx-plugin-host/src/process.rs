//! Starting the JavaScript runtime that runs `host.mjs`.

use std::env;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use crate::JsRuntime;
use crate::error::HostError;

const HOST_SCRIPT: &str = include_str!("../host/host.mjs");

/// `runtime` if given, else `kind`'s binary on `PATH`.
fn find_runtime(kind: JsRuntime, runtime: Option<&Path>) -> Result<PathBuf, HostError> {
    if let Some(path) = runtime {
        return if path.is_file() {
            Ok(path.to_path_buf())
        } else {
            Err(HostError::RuntimeNotFound(path.to_path_buf()))
        };
    }
    let binary = kind.binary();
    env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(&binary))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| HostError::RuntimeNotFound(PathBuf::from(binary)))
}

/// Forward every stdout line of the host into a channel, so reads can time out.
fn read_lines(stdout: impl io::Read + Send + 'static) -> Receiver<io::Result<String>> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    rx
}

/// Start the host for `config` with its options JSON: the child, its stdin, and its
/// stdout as lines.
pub(crate) fn spawn(
    kind: JsRuntime,
    runtime: Option<&Path>,
    config: &Path,
    options: &str,
) -> Result<(Child, ChildStdin, Receiver<io::Result<String>>), HostError> {
    let runtime = find_runtime(kind, runtime)?;
    // The script goes in as an argument, never as a file: a file at a predictable path
    // in the shared temp directory could be planted or squatted by another user.
    let mut child = Command::new(runtime)
        .args(kind.args(HOST_SCRIPT))
        .arg(config)
        .arg(options)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(HostError::Spawn)?;
    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    Ok((child, stdin, read_lines(stdout)))
}
