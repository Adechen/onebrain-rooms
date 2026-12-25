//! Shared MCP keys: typed once, used by every member that turns the server on.
//!
//! The keys live in `mcp_secrets.json` next to the app's config, readable only
//! by the user, apart from the config, the database and exported templates.
//! A member's MCP entry never holds the key itself; at run time
//! [`resolve_shared_keys`] puts it in:
//! - `YOUR_API_KEY`, the catalog's placeholder, becomes the key saved under
//!   the server's own name (`anytype`, `exa`, ...);
//! - `${secret:NAME}` anywhere in a string becomes the key saved as `NAME`,
//!   for servers of the user's own.
//!
//! A reference to a key that is not saved is left as the placeholder, so the
//! run skips that server as it does any server still waiting for a key.

use std::{collections::BTreeMap, path::PathBuf};

use executors::mcp_config::MemberMcpConfig;
use serde_json::Value;
use thiserror::Error;

const PLACEHOLDER_KEY: &str = "YOUR_API_KEY";
const REFERENCE_START: &str = "${secret:";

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
pub fn resolve_shared_keys(
    mut config: MemberMcpConfig,
    keys: &Store,
) -> (MemberMcpConfig, Vec<String>) {
    let mut used = Vec::new();
    for (server_name, server) in config.mcp_servers.iter_mut() {
        resolve_value(server, keys.get(server_name), keys, &mut used);
    }
    used.sort();
    used.dedup();
    (config, used)
}

fn resolve_value(
    value: &mut Value,
    own_key: Option<&String>,
    keys: &Store,
    used: &mut Vec<String>,
) {
    match value {
        Value::String(text) => {
            if let Some(resolved) = resolve_text(text, own_key, keys, used) {
                *text = resolved;
            }
        }
        Value::Array(items) => {
            for item in items {
                resolve_value(item, own_key, keys, used);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                resolve_value(item, own_key, keys, used);
            }
        }
        _ => {}
    }
}

/// The text with its references filled in, or `None` when it has none. One
/// pass from left to right, so a key that itself looks like a reference is
/// never expanded again.
fn resolve_text(
    text: &str,
    own_key: Option<&String>,
    keys: &Store,
    used: &mut Vec<String>,
) -> Option<String> {
    if !text.contains(REFERENCE_START) && !(own_key.is_some() && text.contains(PLACEHOLDER_KEY)) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let reference = rest.find(REFERENCE_START);
        let placeholder = own_key.and_then(|_| rest.find(PLACEHOLDER_KEY));
        match (reference, placeholder) {
            (Some(at), placeholder_at) if placeholder_at.is_none_or(|p| at < p) => {
                let after = &rest[at + REFERENCE_START.len()..];
                match after.find('}') {
                    Some(end) if is_valid_name(&after[..end]) => {
                        out.push_str(&rest[..at]);
                        match keys.get(&after[..end]) {
                            Some(key) => {
                                out.push_str(key);
                                used.push(key.clone());
                            }
                            None => out.push_str(PLACEHOLDER_KEY),
                        }
                        rest = &after[end + 1..];
                    }
                    _ => {
                        out.push_str(&rest[..at + REFERENCE_START.len()]);
                        rest = after;
                    }
                }
            }
            (_, Some(at)) => {
                let key = own_key.expect("placeholder is only searched with a key");
                out.push_str(&rest[..at]);
                out.push_str(key);
                used.push(key.clone());
                rest = &rest[at + PLACEHOLDER_KEY.len()..];
            }
            _ => {
                out.push_str(rest);
                return Some(out);
            }
        }
    }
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

    #[test]
    fn a_catalog_placeholder_takes_the_key_saved_under_the_server_name() {
        let (resolved, used) = resolve_shared_keys(
            config(json!({
                "anytype": {
                    "command": "npx",
                    "env": {"OPENAPI_MCP_HEADERS": "{\"Authorization\":\"Bearer YOUR_API_KEY\"}"}
                },
                "exa": {"url": "https://mcp.exa.ai/mcp", "headers": {"x-api-key": "YOUR_API_KEY"}}
            })),
            &keys(&[("anytype", "any-123")]),
        );
        assert_eq!(
            resolved.mcp_servers["anytype"]["env"]["OPENAPI_MCP_HEADERS"],
            "{\"Authorization\":\"Bearer any-123\"}"
        );
        assert_eq!(
            resolved.mcp_servers["exa"]["headers"]["x-api-key"], "YOUR_API_KEY",
            "no saved key: still waiting for one, so the run skips it"
        );
        assert_eq!(used, vec!["any-123".to_string()]);
    }

    #[test]
    fn a_reference_takes_the_named_key_inside_any_string() {
        let (resolved, used) = resolve_shared_keys(
            config(json!({
                "mine": {
                    "command": "tool",
                    "args": ["--token=${secret:mine.token}", "plain"],
                    "env": {"A": "${secret:missing}", "B": "x ${secret:bad name} y"}
                }
            })),
            &keys(&[("mine.token", "t0k")]),
        );
        let server = &resolved.mcp_servers["mine"];
        assert_eq!(server["args"], json!(["--token=t0k", "plain"]));
        assert_eq!(
            server["env"]["A"], "YOUR_API_KEY",
            "missing key: waits like a placeholder"
        );
        assert_eq!(
            server["env"]["B"], "x ${secret:bad name} y",
            "not a reference: left alone"
        );
        assert_eq!(used, vec!["t0k".to_string()]);
    }

    #[test]
    fn a_key_that_looks_like_a_reference_is_not_expanded_again() {
        let (resolved, _) = resolve_shared_keys(
            config(json!({"s": {"command": "c", "env": {"K": "${secret:a}"}}})),
            &keys(&[("a", "${secret:b}"), ("b", "leak")]),
        );
        assert_eq!(resolved.mcp_servers["s"]["env"]["K"], "${secret:b}");
    }

    #[test]
    fn a_literal_key_typed_into_the_member_is_kept() {
        let input = config(json!({"anytype": {"command": "npx", "env": {"K": "own-key"}}}));
        let (resolved, used) = resolve_shared_keys(input.clone(), &keys(&[("anytype", "shared")]));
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
