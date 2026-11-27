//! The plugin tags a client named config declares, read once at `initialize`.
//!
//! Loading a config runs its plugins' JavaScript, so the server never discovers one:
//! opening a folder must not run its code. The client names the config with
//! `initializationOptions.mjmlConfigPath`, for workspaces it trusts.
//!
//! The server only parses, lints and formats, so it needs the tag lists, not a live
//! host: it starts the host, snapshots its tags and lets it exit. Preprocessors never
//! run, so diagnostics point into the text the editor shows.

use std::path::{Path, PathBuf};

use mjmx_plugin_host::{
    HostConfig, HostError, HostHandle, JS_RUNTIME_ENV, PluginTags, runtime_from_env,
};
use tower_lsp::lsp_types::InitializeParams;

/// The `initializationOptions` key naming the config, as mjml's `mjmlConfigPath`.
const CONFIG_OPTION: &str = "mjmlConfigPath";

/// The workspace root as a local path: `rootUri`, else the first workspace folder.
/// A non file URI (untitled, virtual) has none.
#[allow(deprecated)]
fn root(params: &InitializeParams) -> Option<PathBuf> {
    let uri = params.root_uri.as_ref().or_else(|| {
        params
            .workspace_folders
            .as_ref()?
            .first()
            .map(|folder| &folder.uri)
    })?;
    uri.to_file_path().ok()
}

/// The config to load: `mjmlConfigPath`, a relative path resolving against the root.
/// Without it, none: a `.mjmlconfig` in the root is never loaded on its own.
#[must_use]
pub fn config_path(params: &InitializeParams) -> Option<PathBuf> {
    let named = params
        .initialization_options
        .as_ref()?
        .get(CONFIG_OPTION)?
        .as_str()?;
    let path = PathBuf::from(named);
    Some(match root(params) {
        Some(root) if path.is_relative() => root.join(path),
        _ => path,
    })
}

/// Start a host for `config`, take its tags and let it exit (blocking, up to the
/// host's timeout). `Ok(None)` means the config loads no plugins. The runtime comes
/// from `MJMX_JS_RUNTIME` alone, the server having no flags.
///
/// # Errors
///
/// The start failure as `plugin host: <error>`, for the client's log.
pub fn load(config: &Path) -> Result<Option<PluginTags>, String> {
    let (js_runtime, runtime) =
        runtime_from_env(None).map_err(|err| format!("plugin host: {err}"))?;
    let host_config = HostConfig {
        runtime,
        js_runtime,
        run_preprocessors: false,
        quiet: true,
        ..HostConfig::new(config)
    };
    HostHandle::start(&host_config)
        .map(|host| host.map(|host| host.tags()))
        .map_err(|err| match err {
            HostError::RuntimeNotFound(_) => {
                format!("plugin host: {err} (set {JS_RUNTIME_ENV}=<path>)")
            }
            err => format!("plugin host: {err}"),
        })
}

#[cfg(test)]
mod tests {
    use mjmx_plugin_host::CONFIG_FILE;
    use tower_lsp::lsp_types::{Url, WorkspaceFolder};

    use super::*;

    fn params(root: Option<&Path>, options: Option<serde_json::Value>) -> InitializeParams {
        #[allow(deprecated)]
        InitializeParams {
            root_uri: root.map(|root| Url::from_directory_path(root).expect("absolute")),
            initialization_options: options,
            ..InitializeParams::default()
        }
    }

    fn fragment_case() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/plugins/_host/fragment")
            .canonicalize()
            .expect("fixture")
    }

    #[test]
    fn the_option_wins_and_resolves_against_the_root() {
        let root = fragment_case();
        let named = params(
            Some(&root),
            Some(serde_json::json!({ "mjmlConfigPath": "other/.mjmlconfig" })),
        );
        assert_eq!(config_path(&named), Some(root.join("other/.mjmlconfig")));
        let absolute = params(
            Some(&root),
            Some(serde_json::json!({ "mjmlConfigPath": "/abs/.mjmlconfig" })),
        );
        assert_eq!(
            config_path(&absolute),
            Some(PathBuf::from("/abs/.mjmlconfig"))
        );
    }

    /// Opening a folder must never run its code: a `.mjmlconfig` in the root is
    /// not loaded unless the client names it.
    #[test]
    fn a_root_config_is_never_discovered() {
        let root = fragment_case();
        assert!(root.join(CONFIG_FILE).is_file());
        assert_eq!(config_path(&params(Some(&root), None)), None);
        let folders = InitializeParams {
            workspace_folders: Some(vec![WorkspaceFolder {
                uri: Url::from_directory_path(&root).expect("absolute"),
                name: "fragment".into(),
            }]),
            ..InitializeParams::default()
        };
        assert_eq!(config_path(&folders), None);
    }

    #[test]
    fn a_relative_option_resolves_against_the_first_workspace_folder() {
        let root = fragment_case();
        let folders = InitializeParams {
            workspace_folders: Some(vec![WorkspaceFolder {
                uri: Url::from_directory_path(&root).expect("absolute"),
                name: "fragment".into(),
            }]),
            initialization_options: Some(serde_json::json!({ "mjmlConfigPath": ".mjmlconfig" })),
            ..InitializeParams::default()
        };
        assert_eq!(config_path(&folders), Some(root.join(CONFIG_FILE)));
    }

    #[test]
    fn a_missing_config_fails_to_load() {
        let err = load(Path::new("/no/such/.mjmlconfig")).expect_err("missing");
        assert!(err.starts_with("plugin host:"), "{err}");
    }
}
