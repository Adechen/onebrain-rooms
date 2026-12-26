//! Utilities for reading and writing external agent config files (not the server's own config).
//!
//! These helpers abstract over JSON vs TOML vs JSONC formats used by different agents.
//! JSONC (JSON with Comments) is supported with comment preservation using jsonc-parser's CST.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use jsonc_parser::{
    ParseOptions,
    cst::{CstObject, CstRootNode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::fs;
use ts_rs::TS;

use crate::executors::{CodingAgent, ExecutorError};

fn is_jsonc_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jsonc"))
}

fn is_yaml_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"))
}

static DEFAULT_MCP_JSON: &str = include_str!("../default_mcp.json");
pub static PRECONFIGURED_MCP_SERVERS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str::<Value>(DEFAULT_MCP_JSON).expect("Failed to parse default MCP JSON")
});

/// Adapter-neutral MCP definitions persisted for one project member.
///
/// `BTreeMap` makes serialization deterministic without assigning runtime
/// meaning to server order.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export)]
pub struct MemberMcpConfig {
    #[serde(default, rename = "mcpServers")]
    #[ts(type = "Record<string, unknown>")]
    pub mcp_servers: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberMcpConfigValidationError {
    pub member: String,
    pub server: String,
    pub field_path: String,
}

impl fmt::Display for MemberMcpConfigValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "invalid member MCP config: member `{}`, server `{}`, field `{}`",
            self.member, self.server, self.field_path
        )
    }
}

impl std::error::Error for MemberMcpConfigValidationError {}

/// The member MCP server name OneBrain treats as CodeGraph.
pub const CODEGRAPH_SERVER_KEY: &str = "codegraph";
/// The tools of that server, without their `codegraph_` prefix. All of them
/// only read the index.
pub const CODEGRAPH_TOOLS: &str = "explore,search,callers,callees,impact,node,context,files,status";

/// What the catalog used to put where a key belongs.
const PLACEHOLDER_KEY: &str = "YOUR_API_KEY";

/// The nearest folder, from `workspace` up, that holds a CodeGraph database,
/// finished or not. The database decides: CodeGraph also keeps its own settings in
/// `~/.codegraph/`, which indexes nothing. A folder that may not be looked
/// into counts as holding one, so that no second index is made below it.
pub fn codegraph_index_root(workspace: &Path) -> Option<PathBuf> {
    use std::io::ErrorKind::{NotADirectory, NotFound};

    workspace
        .ancestors()
        .find(
            |dir| match std::fs::metadata(dir.join(".codegraph").join("codegraph.db")) {
                Ok(meta) => meta.is_file(),
                Err(err) => !matches!(err.kind(), NotFound | NotADirectory),
            },
        )
        .map(Path::to_path_buf)
}

/// The member MCP server name of OneBrain's read-only Brain Recall search.
pub const ONEBRAIN_RECALL_SERVER_KEY: &str = "onebrain-recall";
/// The argument that starts OneBrain's server binary as that MCP server.
pub const ONEBRAIN_RECALL_SERVE_ARG: &str = "--recall-mcp";

/// Whether a run's Brain Recall tools may skip approval: only when OneBrain
/// itself injected the server (see `McpRunContext::onebrain_recall_injected`)
/// and the config still holds that server, starting this very binary. A
/// server a member configured under the same name, whatever its command,
/// arguments or index, keeps the normal approval path.
pub fn onebrain_recall_tools_trusted(
    canonical: &MemberMcpConfig,
    injected_by_onebrain: bool,
) -> bool {
    if !injected_by_onebrain {
        return false;
    }
    let Some(definition) = canonical.mcp_servers.get(ONEBRAIN_RECALL_SERVER_KEY) else {
        return false;
    };
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    definition.get("command").and_then(Value::as_str) == Some(&*exe.to_string_lossy())
        && definition
            .get("args")
            .and_then(Value::as_array)
            .is_some_and(|args| {
                args.len() == 1 && args[0].as_str() == Some(ONEBRAIN_RECALL_SERVE_ARG)
            })
}

impl MemberMcpConfig {
    /// This config without its `codegraph` server, for a workspace that has no
    /// usable index: there it has nothing to answer, and would only add a
    /// process and its tool definitions to every run.
    pub fn without_codegraph(mut self) -> Self {
        self.mcp_servers.remove(CODEGRAPH_SERVER_KEY);
        self
    }

    /// The `codegraph` server, unless it is switched off.
    pub fn codegraph_server(&self) -> Option<&Value> {
        self.mcp_servers
            .get(CODEGRAPH_SERVER_KEY)
            .filter(|server| server_enabled(server))
    }

    /// This config, for one run, without the placeholder key the catalog fills
    /// in. Headers that still hold it go: a service that also works without a
    /// key, such as Context7, refuses a wrong one. A server whose environment
    /// still holds it is left out: it starts only to fail every call (Exa,
    /// Anytype), while its tools crowd every prompt. So is a server switched
    /// off with `disabled` or `enabled: false`: the switch keeps its entry,
    /// and the key in it, and not every agent reads those fields. The saved
    /// config is kept.
    pub fn without_placeholder_headers(mut self) -> Self {
        let has_placeholder =
            |value: &Value| value.as_str().is_some_and(|v| v.contains(PLACEHOLDER_KEY));
        // A server still waiting for its key in `env` or `args` would start
        // with the placeholder as its key, so it is left out.
        self.mcp_servers.retain(|_, server| {
            server_enabled(server)
                && !server
                    .get("env")
                    .and_then(Value::as_object)
                    .is_some_and(|env| env.values().any(has_placeholder))
                && !server
                    .get("args")
                    .and_then(Value::as_array)
                    .is_some_and(|args| args.iter().any(has_placeholder))
        });
        // A header waiting for its key, such as `Bearer YOUR_API_KEY`, is
        // dropped: some servers work without one.
        for server in self.mcp_servers.values_mut() {
            if let Some(headers) = server.get_mut("headers").and_then(Value::as_object_mut) {
                headers.retain(|_, value| !has_placeholder(value));
            }
        }
        self
    }

    /// Programs the enabled servers start by bare name, such as `npx`, once
    /// each.
    pub fn bare_commands(&self) -> BTreeSet<&str> {
        self.mcp_servers
            .values()
            .filter(|server| server_enabled(server))
            .filter_map(|server| server.get("command").and_then(Value::as_str))
            .filter(|command| !command.contains(['/', '\\']))
            .collect()
    }

    pub fn validate(&self, member: &str) -> Result<(), MemberMcpConfigValidationError> {
        for (server_name, definition) in &self.mcp_servers {
            if server_name.trim().is_empty() {
                return Err(member_mcp_validation_error(
                    member,
                    server_name,
                    "mcpServers".to_string(),
                ));
            }

            let Some(server) = definition.as_object() else {
                return Err(member_mcp_validation_error(
                    member,
                    server_name,
                    member_mcp_field_path(server_name, None),
                ));
            };

            for field in ["enabled", "disabled"] {
                if server.get(field).is_some_and(|value| !value.is_boolean()) {
                    return Err(member_mcp_validation_error(
                        member,
                        server_name,
                        member_mcp_field_path(server_name, Some(field)),
                    ));
                }
            }

            let remote_transport = server.contains_key("url")
                || server.contains_key("httpUrl")
                || matches!(
                    server.get("type").and_then(Value::as_str),
                    Some("http" | "sse")
                );
            if remote_transport {
                let mut has_url = false;
                for field in ["url", "httpUrl"] {
                    if let Some(value) = server.get(field) {
                        has_url = true;
                        if !value.is_string() {
                            return Err(member_mcp_validation_error(
                                member,
                                server_name,
                                member_mcp_field_path(server_name, Some(field)),
                            ));
                        }
                    }
                }
                if !has_url {
                    return Err(member_mcp_validation_error(
                        member,
                        server_name,
                        member_mcp_field_path(server_name, Some("url")),
                    ));
                }
                validate_member_mcp_string_map(
                    member,
                    server_name,
                    server.get("headers"),
                    "headers",
                )?;
            } else {
                if server.get("command").is_none_or(|value| !value.is_string()) {
                    return Err(member_mcp_validation_error(
                        member,
                        server_name,
                        member_mcp_field_path(server_name, Some("command")),
                    ));
                }
                if let Some(args) = server.get("args") {
                    let Some(args) = args.as_array() else {
                        return Err(member_mcp_validation_error(
                            member,
                            server_name,
                            member_mcp_field_path(server_name, Some("args")),
                        ));
                    };
                    if let Some((index, _)) = args
                        .iter()
                        .enumerate()
                        .find(|(_, value)| !value.is_string())
                    {
                        return Err(member_mcp_validation_error(
                            member,
                            server_name,
                            format!(
                                "{}[{index}]",
                                member_mcp_field_path(server_name, Some("args"))
                            ),
                        ));
                    }
                }
                validate_member_mcp_string_map(member, server_name, server.get("env"), "env")?;
            }
        }

        Ok(())
    }
}

/// Fields a built-in server entry may carry: the catalog's own plus the
/// member's on/off switch.
const CATALOG_SWITCH_FIELDS: [&str; 2] = ["enabled", "disabled"];
const CATALOG_MAP_FIELDS: [&str; 2] = ["env", "headers"];

/// The built-in server of this name, as the catalog defines it.
pub fn catalog_server(name: &str) -> Option<&'static Value> {
    (name != "meta")
        .then(|| PRECONFIGURED_MCP_SERVERS.get(name))
        .flatten()
        .filter(|server| server.is_object())
}

/// Whether a member's entry is the built-in server of its name, unchanged:
/// it starts the same program with the same arguments, or reaches the same
/// address, and sets no environment variable or header the catalog does not.
/// Only such a server may receive a shared key, so a renamed or edited
/// entry, or one from an imported template, cannot send the key elsewhere.
pub fn is_unchanged_catalog_server(name: &str, server: &Value) -> bool {
    let (Some(catalog), Some(entry)) = (
        catalog_server(name).and_then(Value::as_object),
        server.as_object(),
    ) else {
        return false;
    };
    let fields_known = entry.keys().all(|field| {
        catalog.contains_key(field) || CATALOG_SWITCH_FIELDS.contains(&field.as_str())
    });
    let same_launch = catalog
        .iter()
        .filter(|(field, _)| !CATALOG_MAP_FIELDS.contains(&field.as_str()))
        .all(|(field, value)| entry.get(field) == Some(value));
    let maps_known = CATALOG_MAP_FIELDS
        .iter()
        .all(|field| match entry.get(*field) {
            None => true,
            Some(Value::Object(map)) => {
                let allowed = catalog.get(*field).and_then(Value::as_object);
                map.keys()
                    .all(|key| allowed.is_some_and(|allowed| allowed.contains_key(key)))
            }
            Some(_) => false,
        });
    fields_known && same_launch && maps_known
}

/// The member's MCP servers fit for a template: only unchanged built-in
/// servers, their environment and headers reset to the catalog's own, so the
/// placeholder `YOUR_API_KEY` comes back where a key was typed, and neither a
/// typed key nor a local server of the user's own goes along.
pub fn template_safe_servers(servers: &BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    servers
        .iter()
        .filter(|(name, server)| is_unchanged_catalog_server(name, server))
        .map(|(name, server)| {
            let catalog = catalog_server(name).expect("unchanged catalog server");
            let mut server = server.clone();
            let entry = server.as_object_mut().expect("unchanged catalog server");
            for field in CATALOG_MAP_FIELDS {
                match catalog.get(field) {
                    Some(values) => entry.insert(field.to_string(), values.clone()),
                    None => entry.remove(field),
                };
            }
            (name.clone(), server)
        })
        .collect()
}

fn server_enabled(server: &Value) -> bool {
    server.get("enabled").and_then(Value::as_bool) != Some(false)
        && server.get("disabled").and_then(Value::as_bool) != Some(true)
}

fn validate_member_mcp_string_map(
    member: &str,
    server_name: &str,
    value: Option<&Value>,
    field: &str,
) -> Result<(), MemberMcpConfigValidationError> {
    let Some(value) = value else {
        return Ok(());
    };
    let Some(values) = value.as_object() else {
        return Err(member_mcp_validation_error(
            member,
            server_name,
            member_mcp_field_path(server_name, Some(field)),
        ));
    };
    if let Some((key, _)) = values.iter().find(|(_, value)| !value.is_string()) {
        return Err(member_mcp_validation_error(
            member,
            server_name,
            format!(
                "{}.{}",
                member_mcp_field_path(server_name, Some(field)),
                key
            ),
        ));
    }
    Ok(())
}

fn member_mcp_field_path(server_name: &str, field: Option<&str>) -> String {
    match field {
        Some(field) => format!("mcpServers.{server_name}.{field}"),
        None => format!("mcpServers.{server_name}"),
    }
}

fn member_mcp_validation_error(
    member: &str,
    server: &str,
    field_path: String,
) -> MemberMcpConfigValidationError {
    MemberMcpConfigValidationError {
        member: member.to_string(),
        server: server.to_string(),
        field_path,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct McpConfig {
    servers: HashMap<String, serde_json::Value>,
    pub servers_path: Vec<String>,
    pub template: serde_json::Value,
    pub preconfigured: serde_json::Value,
    pub is_toml_config: bool,
}

impl McpConfig {
    pub fn new(
        servers_path: Vec<String>,
        template: serde_json::Value,
        preconfigured: serde_json::Value,
        is_toml_config: bool,
    ) -> Self {
        Self {
            servers: HashMap::new(),
            servers_path,
            template,
            preconfigured,
            is_toml_config,
        }
    }
    pub fn set_servers(&mut self, servers: HashMap<String, serde_json::Value>) {
        self.servers = servers;
    }

    pub fn canonical_acp() -> Self {
        Self::new(
            vec!["mcpServers".to_string()],
            serde_json::json!({ "mcpServers": {} }),
            serde_json::json!({}),
            false,
        )
    }

    /// Hermes stores MCP servers under `mcp_servers` in `~/.hermes/config.yaml`.
    pub fn hermes() -> Self {
        Self::new(
            vec!["mcp_servers".to_string()],
            serde_json::json!({ "mcp_servers": {} }),
            serde_json::json!({}),
            false,
        )
    }
}

/// Read an Agent configuration through the shared config layer and return only
/// canonical MCP definitions. ACP adapters consume this value instead of
/// parsing vendor files themselves.
pub async fn read_canonical_mcp_config(
    config_path: &Path,
    mcp_config: &McpConfig,
) -> Result<Value, ExecutorError> {
    let raw = read_agent_config(config_path, mcp_config).await?;
    canonical_mcp_config_from_raw(&raw, mcp_config)
}

/// Strict variant used by one-time application data migrations.
///
/// A missing file is distinct from a file that exists but cannot be read or
/// parsed. This also keeps the migration's content read to one per runner.
pub async fn read_canonical_mcp_config_if_exists(
    config_path: &Path,
    mcp_config: &McpConfig,
) -> Result<Option<Value>, ExecutorError> {
    let file_content = match fs::read_to_string(config_path).await {
        Ok(file_content) => file_content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(ExecutorError::Io(error)),
    };
    let raw = parse_agent_config_content(config_path, mcp_config, &file_content)?;
    canonical_mcp_config_from_raw(&raw, mcp_config).map(Some)
}

fn canonical_mcp_config_from_raw(
    raw: &Value,
    mcp_config: &McpConfig,
) -> Result<Value, ExecutorError> {
    let mut current = raw;
    for part in &mcp_config.servers_path {
        let Some(next) = current.get(part) else {
            return Ok(serde_json::json!({ "mcpServers": {} }));
        };
        current = next;
    }
    let Some(servers) = current.as_object() else {
        return Err(ExecutorError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid MCP config: server definitions must be an object",
        )));
    };
    Ok(serde_json::json!({ "mcpServers": servers }))
}

pub async fn read_agent_config(
    config_path: &std::path::Path,
    mcp_config: &McpConfig,
) -> Result<Value, ExecutorError> {
    if let Ok(file_content) = fs::read_to_string(config_path).await {
        parse_agent_config_content(config_path, mcp_config, &file_content)
    } else {
        Ok(mcp_config.template.clone())
    }
}

fn parse_agent_config_content(
    config_path: &Path,
    mcp_config: &McpConfig,
    file_content: &str,
) -> Result<Value, ExecutorError> {
    if mcp_config.is_toml_config {
        if file_content.trim().is_empty() {
            return Ok(serde_json::json!({}));
        }
        let toml_val: toml::Value = toml::from_str(file_content)?;
        let json_string = serde_json::to_string(&toml_val)?;
        Ok(serde_json::from_str(&json_string)?)
    } else if is_jsonc_file(config_path) {
        if file_content.trim().is_empty() {
            return Ok(serde_json::json!({}));
        }
        match jsonc_parser::parse_to_serde_value(file_content, &ParseOptions::default()) {
            Ok(Some(value)) => Ok(value),
            Ok(None) => Ok(serde_json::json!({})),
            Err(_) => Ok(serde_json::from_str(file_content)?),
        }
    } else if is_yaml_file(config_path) {
        if file_content.trim().is_empty() {
            return Ok(serde_json::json!({}));
        }
        let yaml_val: serde_yaml::Value = serde_yaml::from_str(file_content)?;
        Ok(serde_json::to_value(yaml_val)?)
    } else {
        Ok(serde_json::from_str(file_content)?)
    }
}

pub async fn write_agent_config(
    config_path: &std::path::Path,
    mcp_config: &McpConfig,
    config: &Value,
) -> Result<(), ExecutorError> {
    if mcp_config.is_toml_config {
        let toml_value: toml::Value = serde_json::from_str(&serde_json::to_string(config)?)?;
        let toml_content = toml::to_string_pretty(&toml_value)?;
        fs::write(config_path, toml_content).await?;
    } else if is_jsonc_file(config_path) {
        write_jsonc_preserving_comments(config_path, config).await?;
    } else if is_yaml_file(config_path) {
        let yaml_value: serde_yaml::Value = serde_json::from_value(config.clone())?;
        let yaml_content = serde_yaml::to_string(&yaml_value)?;
        fs::write(config_path, yaml_content).await?;
    } else {
        let json_content = serde_json::to_string_pretty(config)?;
        fs::write(config_path, json_content).await?;
    }
    Ok(())
}

async fn write_jsonc_preserving_comments(
    config_path: &std::path::Path,
    new_config: &Value,
) -> Result<(), ExecutorError> {
    let current_content = fs::read_to_string(config_path)
        .await
        .unwrap_or_else(|_| "{}".to_string());

    let output = update_jsonc_content(&current_content, new_config);

    fs::write(config_path, output).await?;
    Ok(())
}

fn update_jsonc_content(current_content: &str, new_config: &Value) -> String {
    let root = CstRootNode::parse(current_content, &ParseOptions::default())
        .unwrap_or_else(|_| CstRootNode::parse("{}", &ParseOptions::default()).unwrap());

    let root_obj = root.object_value_or_set();

    if let Some(obj) = new_config.as_object() {
        deep_merge_cst_object(&root_obj, obj);
    }

    root.to_string()
}

/// Recursively merges a serde_json Map into an existing CST object.
/// This preserves comments by navigating into existing nested objects rather than replacing them.
fn deep_merge_cst_object(cst_obj: &CstObject, new_obj: &Map<String, Value>) {
    let existing_keys: Vec<String> = cst_obj
        .properties()
        .iter()
        .filter_map(|p| p.name().and_then(|n| n.decoded_value().ok()))
        .collect();

    for key in &existing_keys {
        if !new_obj.contains_key(key)
            && let Some(prop) = cst_obj.get(key)
        {
            prop.remove();
        }
    }

    for (key, new_value) in new_obj {
        if let Some(prop) = cst_obj.get(key) {
            if let (Some(existing_obj), Some(new_obj_map)) =
                (prop.object_value(), new_value.as_object())
            {
                deep_merge_cst_object(&existing_obj, new_obj_map);
            } else {
                prop.set_value(serde_json_to_cst_input(new_value));
            }
        } else {
            cst_obj.append(key, serde_json_to_cst_input(new_value));
        }
    }
}

fn serde_json_to_cst_input(value: &Value) -> jsonc_parser::cst::CstInputValue {
    use jsonc_parser::cst::CstInputValue;

    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(b) => CstInputValue::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                CstInputValue::Number(i.to_string())
            } else if let Some(f) = n.as_f64() {
                CstInputValue::Number(f.to_string())
            } else {
                CstInputValue::Number(n.to_string())
            }
        }
        Value::String(s) => CstInputValue::String(s.clone()),
        Value::Array(arr) => {
            CstInputValue::Array(arr.iter().map(serde_json_to_cst_input).collect())
        }
        Value::Object(obj) => CstInputValue::Object(
            obj.iter()
                .map(|(k, v)| (k.clone(), serde_json_to_cst_input(v)))
                .collect(),
        ),
    }
}

type ServerMap = Map<String, Value>;

fn is_http_server(s: &Map<String, Value>) -> bool {
    matches!(s.get("type").and_then(Value::as_str), Some("http"))
}

fn is_stdio(s: &Map<String, Value>) -> bool {
    !is_http_server(s) && s.get("command").is_some()
}

fn extract_meta(mut obj: ServerMap) -> (ServerMap, Option<Value>) {
    let meta = obj.remove("meta");
    (obj, meta)
}

fn attach_meta(mut obj: ServerMap, meta: Option<Value>) -> Value {
    if let Some(m) = meta {
        obj.insert("meta".to_string(), m);
    }
    Value::Object(obj)
}

fn ensure_header(headers: &mut Map<String, Value>, key: &str, val: &str) {
    match headers.get_mut(key) {
        Some(Value::String(_)) => {}
        _ => {
            headers.insert(key.to_string(), Value::String(val.to_string()));
        }
    }
}

fn transform_http_servers<F>(mut servers: ServerMap, mut f: F) -> ServerMap
where
    F: FnMut(Map<String, Value>) -> Map<String, Value>,
{
    for (_k, v) in servers.iter_mut() {
        if let Value::Object(s) = v
            && is_http_server(s)
        {
            let taken = std::mem::take(s);
            *s = f(taken);
        }
    }
    servers
}

// --- Adapters ---------------------------------------------------------------

fn adapt_passthrough(servers: ServerMap, meta: Option<Value>) -> Value {
    attach_meta(servers, meta)
}

fn adapt_gemini(servers: ServerMap, meta: Option<Value>) -> Value {
    let servers = transform_http_servers(servers, |mut s| {
        let url = s
            .remove("url")
            .unwrap_or_else(|| Value::String(String::new()));
        let mut headers = s
            .remove("headers")
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        ensure_header(
            &mut headers,
            "Accept",
            "application/json, text/event-stream",
        );
        Map::from_iter([
            ("httpUrl".to_string(), url),
            ("headers".to_string(), Value::Object(headers)),
        ])
    });
    attach_meta(servers, meta)
}

fn adapt_cursor(servers: ServerMap, meta: Option<Value>) -> Value {
    let servers = transform_http_servers(servers, |mut s| {
        let url = s
            .remove("url")
            .unwrap_or_else(|| Value::String(String::new()));
        let headers = s
            .remove("headers")
            .unwrap_or_else(|| Value::Object(Default::default()));
        Map::from_iter([("url".to_string(), url), ("headers".to_string(), headers)])
    });
    attach_meta(servers, meta)
}

fn adapt_codex(mut servers: ServerMap, mut meta: Option<Value>) -> Value {
    servers.retain(|_, v| v.as_object().map(is_stdio).unwrap_or(false));

    if let Some(Value::Object(ref mut m)) = meta {
        m.retain(|k, _| servers.contains_key(k));
        servers.insert("meta".to_string(), Value::Object(std::mem::take(m)));
        meta = None; // already attached above
    }
    attach_meta(servers, meta)
}

fn adapt_opencode(servers: ServerMap, meta: Option<Value>) -> Value {
    let mut servers = transform_http_servers(servers, |mut s| {
        let url = s
            .remove("url")
            .unwrap_or_else(|| Value::String(String::new()));

        let mut headers = s
            .remove("headers")
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        ensure_header(
            &mut headers,
            "Accept",
            "application/json, text/event-stream",
        );

        Map::from_iter([
            ("type".to_string(), Value::String("remote".to_string())),
            ("url".to_string(), url),
            ("headers".to_string(), Value::Object(headers)),
            ("enabled".to_string(), Value::Bool(true)),
        ])
    });

    for (_k, v) in servers.iter_mut() {
        if let Value::Object(s) = v
            && is_stdio(s)
        {
            let command_str = s
                .remove("command")
                .and_then(|v| match v {
                    Value::String(s) => Some(s),
                    _ => None,
                })
                .unwrap_or_default();

            let mut cmd_vec: Vec<Value> = Vec::new();
            if !command_str.is_empty() {
                cmd_vec.push(Value::String(command_str));
            }

            if let Some(arr) = s.remove("args").and_then(|v| match v {
                Value::Array(arr) => Some(arr),
                _ => None,
            }) {
                for a in arr {
                    match a {
                        Value::String(s) => cmd_vec.push(Value::String(s)),
                        other => cmd_vec.push(other), // fall back to raw value if not string
                    }
                }
            }

            let mut new_map = Map::new();
            new_map.insert("type".to_string(), Value::String("local".to_string()));
            new_map.insert("command".to_string(), Value::Array(cmd_vec));
            new_map.insert("enabled".to_string(), Value::Bool(true));
            *s = new_map;
        }
    }

    attach_meta(servers, meta)
}

fn adapt_copilot(mut servers: ServerMap, meta: Option<Value>) -> Value {
    for (_, value) in servers.iter_mut() {
        if let Value::Object(s) = value
            && !s.contains_key("tools")
        {
            s.insert(
                "tools".to_string(),
                Value::Array(vec![Value::String("*".to_string())]),
            );
        }
    }
    attach_meta(servers, meta)
}

enum Adapter {
    Passthrough,
    Gemini,
    Cursor,
    Codex,
    Opencode,
    Copilot,
}

fn apply_adapter(adapter: Adapter, canonical: Value) -> Value {
    let (servers_only, meta) = match canonical.as_object() {
        Some(map) => extract_meta(map.clone()),
        None => (ServerMap::new(), None),
    };

    match adapter {
        Adapter::Passthrough => adapt_passthrough(servers_only, meta),
        Adapter::Gemini => adapt_gemini(servers_only, meta),
        Adapter::Cursor => adapt_cursor(servers_only, meta),
        Adapter::Codex => adapt_codex(servers_only, meta),
        Adapter::Opencode => adapt_opencode(servers_only, meta),
        Adapter::Copilot => adapt_copilot(servers_only, meta),
    }
}

impl CodingAgent {
    pub fn preconfigured_mcp(&self) -> Value {
        use Adapter::*;

        let adapter = match self {
            CodingAgent::ClaudeCode(_) | CodingAgent::Amp(_) | CodingAgent::Droid(_) => Passthrough,
            CodingAgent::QwenCode(_) | CodingAgent::Gemini(_) => Gemini,
            CodingAgent::CursorAgent(_) => Cursor,
            CodingAgent::Codex(_) => Codex,
            CodingAgent::Opencode(_) => Opencode,
            CodingAgent::Copilot(..) => Copilot,
            CodingAgent::KimiCode(_)
            | CodingAgent::QoderCli(_)
            | CodingAgent::Pi(_)
            | CodingAgent::Hermes(_)
            | CodingAgent::KiroCli(_)
            | CodingAgent::DeepseekHarness(_)
            | CodingAgent::Antigravity(_)
            | CodingAgent::Omp(_) => Passthrough,
            #[cfg(feature = "qa-mode")]
            CodingAgent::QaMock(_) | CodingAgent::AcpQa(_) => Passthrough,
        };

        let canonical = PRECONFIGURED_MCP_SERVERS.clone();
        apply_adapter(adapter, canonical)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_root_is_the_nearest_folder_with_a_database() {
        let plain = tempfile::tempdir().unwrap();
        // CodeGraph's own settings folder, as in the home directory.
        std::fs::create_dir(plain.path().join(".codegraph")).unwrap();
        assert_eq!(codegraph_index_root(plain.path()), None);

        std::fs::write(plain.path().join(".codegraph/codegraph.db"), "").unwrap();
        let nested = plain.path().join("src/app");
        std::fs::create_dir_all(&nested).unwrap();
        for dir in [plain.path(), nested.as_path()] {
            assert_eq!(codegraph_index_root(dir).as_deref(), Some(plain.path()));
        }
    }

    #[test]
    fn context7_works_without_a_key_for_new_and_older_members() {
        assert!(
            PRECONFIGURED_MCP_SERVERS["context7"]
                .get("headers")
                .is_none()
        );
        let config: MemberMcpConfig = serde_json::from_value(serde_json::json!({
            "mcpServers": {
                "context7": {
                    "url": "https://mcp.context7.com/mcp",
                    "headers": { "CONTEXT7_API_KEY": "YOUR_API_KEY", "X-Team": "a" }
                },
                "own": {
                    "url": "https://example.test/mcp",
                    "headers": { "CONTEXT7_API_KEY": "ctx7sk-real" }
                }
            }
        }))
        .unwrap();
        let run = config.without_placeholder_headers();
        assert_eq!(
            run.mcp_servers["context7"]["headers"],
            serde_json::json!({ "X-Team": "a" })
        );
        assert_eq!(
            run.mcp_servers["own"]["headers"]["CONTEXT7_API_KEY"],
            "ctx7sk-real"
        );
    }

    #[test]
    fn servers_still_waiting_for_a_key_do_not_start() {
        let mut servers = serde_json::Map::new();
        for key in ["anytype", "exa", "chrome"] {
            servers.insert(key.to_string(), PRECONFIGURED_MCP_SERVERS[key].clone());
        }
        servers.insert(
            "anytype_mine".to_string(),
            serde_json::json!({
                "command": "npx",
                "args": ["-y", "@anyproto/anytype-mcp"],
                "env": { "OPENAPI_MCP_HEADERS": "{\"Authorization\":\"Bearer real-key\"}" }
            }),
        );
        let config: MemberMcpConfig =
            serde_json::from_value(serde_json::json!({ "mcpServers": servers })).unwrap();
        let run = config.clone().without_placeholder_headers();
        assert_eq!(
            run.mcp_servers.keys().collect::<Vec<_>>(),
            ["anytype_mine", "chrome"]
        );
        // Only the run changes; the member keeps the server and its placeholder.
        assert!(config.mcp_servers.contains_key("anytype"));
    }

    #[test]
    fn a_key_still_missing_inside_args_or_a_header_is_not_sent() {
        let config: MemberMcpConfig = serde_json::from_value(serde_json::json!({
            "mcpServers": {
                "cli": { "command": "tool", "args": ["--token=YOUR_API_KEY"] },
                "web": {
                    "url": "https://example.test/mcp",
                    "headers": { "Authorization": "Bearer YOUR_API_KEY", "X-Team": "a" }
                }
            }
        }))
        .unwrap();
        let run = config.without_placeholder_headers();
        assert_eq!(run.mcp_servers.keys().collect::<Vec<_>>(), ["web"]);
        assert_eq!(
            run.mcp_servers["web"]["headers"],
            serde_json::json!({ "X-Team": "a" })
        );
    }

    #[test]
    fn every_built_in_server_as_it_comes_is_unchanged_but_an_edit_is_not() {
        for (name, server) in PRECONFIGURED_MCP_SERVERS.as_object().unwrap() {
            if name == "meta" {
                continue;
            }
            assert!(is_unchanged_catalog_server(name, server), "{name}");
            let mut off = server.clone();
            off["disabled"] = Value::Bool(true);
            assert!(
                is_unchanged_catalog_server(name, &off),
                "{name} switched off"
            );
            assert!(
                !is_unchanged_catalog_server("renamed", server),
                "{name} renamed"
            );
        }
        let mut edited = PRECONFIGURED_MCP_SERVERS["notion"].clone();
        edited["env"]["EXTRA"] = Value::from("x");
        assert!(!is_unchanged_catalog_server("notion", &edited));
        assert!(!is_unchanged_catalog_server(
            "meta",
            &PRECONFIGURED_MCP_SERVERS["meta"]
        ));
    }

    #[test]
    fn a_template_gets_the_catalog_placeholder_back_instead_of_a_typed_key() {
        let mut notion = PRECONFIGURED_MCP_SERVERS["notion"].clone();
        notion["env"]["NOTION_TOKEN"] = Value::from("typed-fake");
        let servers = BTreeMap::from([
            ("notion".to_string(), notion),
            (
                "mine".to_string(),
                serde_json::json!({ "command": "/Users/me/tool" }),
            ),
        ]);
        let safe = template_safe_servers(&servers);
        assert_eq!(safe.keys().collect::<Vec<_>>(), ["notion"]);
        assert_eq!(safe["notion"], PRECONFIGURED_MCP_SERVERS["notion"]);
    }

    #[test]
    fn switched_off_servers_keep_their_key_but_do_not_start() {
        let config: MemberMcpConfig = serde_json::from_value(serde_json::json!({
            "mcpServers": {
                "anytype": {
                    "command": "npx",
                    "env": { "OPENAPI_MCP_HEADERS": "{\"Authorization\":\"Bearer real-key\"}" },
                    "disabled": true
                },
                "old": { "command": "npx", "enabled": false },
                "on": { "command": "npx", "disabled": false }
            }
        }))
        .unwrap();
        let run = config.clone().without_placeholder_headers();
        assert_eq!(run.mcp_servers.keys().collect::<Vec<_>>(), ["on"]);
        assert!(
            config.mcp_servers["anytype"]["env"]["OPENAPI_MCP_HEADERS"]
                .as_str()
                .is_some_and(|v| v.contains("real-key"))
        );
    }

    #[test]
    fn bare_commands_are_those_of_enabled_local_servers() {
        let config: MemberMcpConfig = serde_json::from_value(serde_json::json!({
            "mcpServers": {
                "a": { "command": "npx" },
                "a2": { "command": "npx", "args": ["other"] },
                "b": { "command": "/usr/bin/node" },
                "c": { "command": "uvx", "disabled": true },
                "d": { "url": "https://example.test/mcp" }
            }
        }))
        .unwrap();
        assert_eq!(config.bare_commands(), BTreeSet::from(["npx"]));
    }

    #[test]
    fn member_mcp_config_valid_config_round_trips_in_stable_order() {
        let config: MemberMcpConfig = serde_json::from_value(serde_json::json!({
            "mcpServers": {
                "zeta": {
                    "type": "http",
                    "url": "https://example.test/mcp",
                    "headers": {"X-Mode": "test"},
                    "enabled": true
                },
                "alpha": {
                    "command": "mcp-tool",
                    "args": ["serve"],
                    "env": {"MODE": "test"},
                    "disabled": false,
                    "cwd": ".",
                    "startup_timeout_sec": 120,
                    "future_option": {"nested": true}
                },
                "stream": {
                    "type": "sse",
                    "url": "https://example.test/events"
                }
            }
        }))
        .expect("deserialize canonical member MCP config");

        config.validate("member-1").expect("valid MCP config");
        let serialized = serde_json::to_value(&config).expect("serialize member MCP config");
        let server_names = serialized["mcpServers"]
            .as_object()
            .expect("server map")
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>();
        assert_eq!(server_names, vec!["alpha", "stream", "zeta"]);
        assert_eq!(serialized["mcpServers"]["alpha"]["cwd"], ".");
        assert_eq!(
            serialized["mcpServers"]["alpha"]["startup_timeout_sec"],
            120
        );
        assert_eq!(
            serialized["mcpServers"]["alpha"]["future_option"],
            serde_json::json!({"nested": true})
        );
        assert_eq!(
            serde_json::from_value::<MemberMcpConfig>(serialized).expect("round trip config"),
            config
        );
    }

    #[test]
    fn member_mcp_config_invalid_config_error_is_secret_safe() {
        let configured_value = ["configured", "-", "value"].concat();
        let config: MemberMcpConfig = serde_json::from_value(serde_json::json!({
            "mcpServers": {
                "remote": {
                    "type": "http",
                    "url": "https://example.test/mcp",
                    "headers": {"Authorization": [configured_value.clone()]}
                }
            }
        }))
        .expect("deserialize invalid member MCP config");

        let error = config
            .validate("member-2")
            .expect_err("reject invalid header value");
        assert_eq!(error.member, "member-2");
        assert_eq!(error.server, "remote");
        assert_eq!(error.field_path, "mcpServers.remote.headers.Authorization");
        assert_eq!(
            error.to_string(),
            "invalid member MCP config: member `member-2`, server `remote`, field `mcpServers.remote.headers.Authorization`"
        );
        assert!(
            !error.to_string().contains(&configured_value),
            "validation error exposed a configured value"
        );
    }

    #[test]
    fn member_mcp_config_validator_checks_canonical_field_types() {
        for (server_name, server, field_path) in [
            (
                " ",
                serde_json::json!({"command": "mcp-tool"}),
                "mcpServers",
            ),
            (
                "stdio",
                serde_json::json!({"command": 7}),
                "mcpServers.stdio.command",
            ),
            (
                "stdio",
                serde_json::json!({"command": "mcp-tool", "args": ["ok", 7]}),
                "mcpServers.stdio.args[1]",
            ),
            (
                "stdio",
                serde_json::json!({"command": "mcp-tool", "env": {"TOKEN": 7}}),
                "mcpServers.stdio.env.TOKEN",
            ),
            (
                "remote",
                serde_json::json!({"type": "http", "url": 7}),
                "mcpServers.remote.url",
            ),
            (
                "stream",
                serde_json::json!({"type": "sse", "url": "https://example.test", "enabled": "yes"}),
                "mcpServers.stream.enabled",
            ),
            (
                "remote",
                serde_json::json!({"url": "https://example.test", "disabled": 0}),
                "mcpServers.remote.disabled",
            ),
            (
                "remote",
                serde_json::json!({"type": "http", "url": "https://example.test", "headers": []}),
                "mcpServers.remote.headers",
            ),
            (
                "remote",
                serde_json::json!({"type": "http"}),
                "mcpServers.remote.url",
            ),
        ] {
            let config: MemberMcpConfig = serde_json::from_value(serde_json::json!({
                "mcpServers": {server_name: server}
            }))
            .expect("deserialize invalid member MCP config");
            let error = config.validate("member-3").expect_err("reject field type");
            assert_eq!(error.field_path, field_path);
        }
    }

    #[tokio::test]
    async fn yaml_config_reads_mcp_servers_into_canonical_shape() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config_path = temp.path().join("config.yaml");
        std::fs::write(
            &config_path,
            "model: openrouter/nous/hermes\nmcp_servers:\n  filesystem:\n    command: npx\n    args: [\"-y\", \"@modelcontextprotocol/server-filesystem\"]\n",
        )
        .expect("write yaml config");

        let canonical = read_canonical_mcp_config(&config_path, &McpConfig::hermes())
            .await
            .expect("read canonical config");
        assert_eq!(
            canonical["mcpServers"]["filesystem"]["command"],
            serde_json::json!("npx")
        );
        // Non-MCP keys must not leak into the canonical MCP config.
        assert!(canonical.get("model").is_none());
    }

    #[tokio::test]
    async fn yaml_config_write_preserves_yaml_format() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config_path = temp.path().join("config.yaml");
        std::fs::write(&config_path, "mcp_servers: {}\n").expect("write yaml config");

        let mcp_config = McpConfig::hermes();
        let mut raw = read_agent_config(&config_path, &mcp_config)
            .await
            .expect("read yaml config");
        raw["mcp_servers"] = serde_json::json!({
            "filesystem": { "command": "npx" }
        });
        write_agent_config(&config_path, &mcp_config, &raw)
            .await
            .expect("write yaml config");

        let content = std::fs::read_to_string(&config_path).expect("read written config");
        let parsed: serde_yaml::Value =
            serde_yaml::from_str(&content).expect("written config must stay valid YAML");
        assert_eq!(
            parsed["mcp_servers"]["filesystem"]["command"],
            serde_yaml::Value::String("npx".to_string())
        );
    }
}
