//! Which JavaScript runtime runs the host, and how each one is started.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use crate::JS_RUNTIME_ENV;

/// The runtimes the host runs under, as the `--js-runtime` flag spells them.
const NAMES: &str = "node, bun or deno";

/// A JavaScript runtime the host can run under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JsRuntime {
    #[default]
    Node,
    Bun,
    Deno,
}

impl JsRuntime {
    /// The name, as the flag and the binary spell it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Bun => "bun",
            Self::Deno => "deno",
        }
    }

    /// The binary to look up on `PATH`.
    #[must_use]
    pub fn binary(self) -> String {
        if cfg!(windows) {
            format!("{}.exe", self.name())
        } else {
            self.name().to_string()
        }
    }

    /// The arguments before the config and the options. Bun and Deno would
    /// otherwise download a missing package (Bun's auto install; Deno through a
    /// `deno.json` in the working directory), so both are told not to.
    #[must_use]
    pub fn args(self, script: &str) -> Vec<&str> {
        match self {
            Self::Node => vec!["--input-type=module", "--eval", script],
            Self::Bun => vec!["--no-install", "--input-type=module", "--eval", script],
            Self::Deno => vec!["eval", "--no-config", "--no-npm", "--no-remote", script],
        }
    }

    /// The runtime a binary's path names: its file stem, after resolving symlinks
    /// (Homebrew's `bin/bun` points into the Cellar), starting with `bun`, `deno`
    /// or `node`. A wrapper script names none.
    #[must_use]
    pub fn detect(path: &Path) -> Option<Self> {
        let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let stem = real.file_stem()?.to_str()?.to_ascii_lowercase();
        [Self::Bun, Self::Deno, Self::Node]
            .into_iter()
            .find(|runtime| stem.starts_with(runtime.name()))
    }
}

impl fmt::Display for JsRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for JsRuntime {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        [Self::Node, Self::Bun, Self::Deno]
            .into_iter()
            .find(|runtime| runtime.name() == name)
            .ok_or_else(|| format!("unknown JavaScript runtime `{name}`; use {NAMES}"))
    }
}

/// The runtime to run and its binary path (`None`: look it up on `PATH`), from the
/// flag and `MJMX_JS_RUNTIME`'s path.
///
/// With a path, its runtime is the flag's, else the one the path names, else Node.
/// A path naming a different runtime than the flag is an error; a wrapper script
/// names none and takes the flag.
///
/// # Errors
///
/// The flag and the path disagree.
pub fn resolve_runtime(
    flag: Option<JsRuntime>,
    env: Option<PathBuf>,
) -> Result<(JsRuntime, Option<PathBuf>), String> {
    let Some(path) = env else {
        return Ok((flag.unwrap_or_default(), None));
    };
    let detected = JsRuntime::detect(&path);
    match (flag, detected) {
        (Some(flag), Some(detected)) if flag != detected => Err(format!(
            "{JS_RUNTIME_ENV} names {detected} but --js-runtime is {flag}"
        )),
        (Some(runtime), _) | (None, Some(runtime)) => Ok((runtime, Some(path))),
        (None, None) => Ok((JsRuntime::Node, Some(path))),
    }
}

/// [`resolve_runtime`] with the path read from `MJMX_JS_RUNTIME`; what every front
/// end calls.
///
/// # Errors
///
/// The flag and the path disagree.
pub fn runtime_from_env(flag: Option<JsRuntime>) -> Result<(JsRuntime, Option<PathBuf>), String> {
    resolve_runtime(flag, std::env::var_os(JS_RUNTIME_ENV).map(PathBuf::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_runtime_gets_its_arguments() {
        assert_eq!(
            JsRuntime::Node.args("s"),
            ["--input-type=module", "--eval", "s"]
        );
        assert_eq!(
            JsRuntime::Bun.args("s"),
            ["--no-install", "--input-type=module", "--eval", "s"]
        );
        assert_eq!(
            JsRuntime::Deno.args("s"),
            ["eval", "--no-config", "--no-npm", "--no-remote", "s"]
        );
    }

    #[test]
    fn a_path_names_its_runtime_by_stem_prefix() {
        let named = |path: &str| JsRuntime::detect(Path::new(path));
        assert_eq!(named("/x/bun"), Some(JsRuntime::Bun));
        assert_eq!(named("/x/bun-canary"), Some(JsRuntime::Bun));
        assert_eq!(named("/x/deno.exe"), Some(JsRuntime::Deno));
        assert_eq!(named("/x/node"), Some(JsRuntime::Node));
        assert_eq!(named("/x/wrapper"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_names_its_target() {
        let dir = std::env::temp_dir().join(format!("mjmx-runtime-detect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let target = dir.join("bun");
        std::fs::write(&target, "").expect("target");
        let link = dir.join("run");
        std::os::unix::fs::symlink(&target, &link).expect("link");
        let detected = JsRuntime::detect(&link);
        std::fs::remove_dir_all(&dir).expect("cleanup");
        assert_eq!(detected, Some(JsRuntime::Bun));
    }

    #[test]
    fn the_flag_and_the_path_resolve_by_one_rule() {
        let path = |p: &str| Some(PathBuf::from(p));
        assert_eq!(resolve_runtime(None, None), Ok((JsRuntime::Node, None)));
        assert_eq!(
            resolve_runtime(Some(JsRuntime::Deno), None),
            Ok((JsRuntime::Deno, None))
        );
        assert_eq!(
            resolve_runtime(None, path("/x/bun")),
            Ok((JsRuntime::Bun, path("/x/bun")))
        );
        assert_eq!(
            resolve_runtime(None, path("/x/wrapper")),
            Ok((JsRuntime::Node, path("/x/wrapper")))
        );
        assert_eq!(
            resolve_runtime(Some(JsRuntime::Bun), path("/x/bun")),
            Ok((JsRuntime::Bun, path("/x/bun")))
        );
        assert_eq!(
            resolve_runtime(Some(JsRuntime::Deno), path("/x/wrapper")),
            Ok((JsRuntime::Deno, path("/x/wrapper")))
        );
        let err = resolve_runtime(Some(JsRuntime::Deno), path("/x/bun")).expect_err("disagree");
        assert_eq!(err, "MJMX_JS_RUNTIME names bun but --js-runtime is deno");
    }

    #[test]
    fn the_flag_parses_the_three_names() {
        assert_eq!("bun".parse(), Ok(JsRuntime::Bun));
        assert_eq!("deno".parse(), Ok(JsRuntime::Deno));
        assert_eq!("node".parse(), Ok(JsRuntime::Node));
        let err = "nodejs".parse::<JsRuntime>().expect_err("unknown");
        assert!(err.contains("node, bun or deno"), "{err}");
    }
}
