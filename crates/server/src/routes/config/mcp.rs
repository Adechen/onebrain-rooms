
/// The built-in servers, plus CodeGraph when it is installed on this machine.
fn member_mcp_catalog_with(codegraph: Option<Value>) -> McpConfig {
    let mut preconfigured = PRECONFIGURED_MCP_SERVERS.clone();
    if let (Some(server), Some(servers)) = (codegraph, preconfigured.as_object_mut()) {
        servers.insert(
            executors::mcp_config::CODEGRAPH_SERVER_KEY.to_string(),
            server,
        );
        if let Some(meta) = servers.get_mut("meta").and_then(Value::as_object_mut) {
            meta.insert(
                executors::mcp_config::CODEGRAPH_SERVER_KEY.to_string(),
                json!({
                    "name": "CodeGraph",
                    "description": "Code knowledge graph: definitions, callers and impact in one call. Starts only in a workspace with a .codegraph/ index.",
                    "url": "https://github.com/colbymchenry/codegraph"
                }),
            );
        }
    }
    McpConfig::new(
        vec!["mcpServers".to_string()],
        json!({ "mcpServers": {} }),
        preconfigured,
        false,
    )
}

/// Tools CodeGraph exposes to members (its own default is a smaller set).
const CODEGRAPH_TOOLS: &str = "explore,search,callers,callees,impact,node,context,files,status";

/// A CodeGraph server definition with absolute paths, so it starts even when
/// the app was opened from Finder without the shell's PATH. An npm install is
/// a JS script: it runs with the `node` installed beside it.
async fn detect_codegraph_server() -> Option<Value> {
    let bin = utils::shell::resolve_executable_path("codegraph").await?;
    let script = std::fs::canonicalize(&bin).ok()?;
    let is_js = script
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext, "js" | "mjs" | "cjs"));
    let (command, mut args) = if is_js {
        let beside = bin.parent().map(|dir| dir.join("node")).filter(|p| p.is_file());
        let node = match beside {
            Some(node) => node,
            None => utils::shell::resolve_executable_path("node").await?,
        };
        (node, vec![script.to_string_lossy().into_owned()])
    } else {
        (script, Vec::new())
    };
    args.extend(["serve", "--mcp", "--no-telemetry"].map(String::from));
    Some(json!({
        "command": command.to_string_lossy(),
        "args": args,
        "env": { "CODEGRAPH_MCP_TOOLS": CODEGRAPH_TOOLS }
    }))
}

async fn get_member_mcp_catalog() -> ResponseJson<ApiResponse<McpConfig>> {
    let codegraph = detect_codegraph_server().await;
    ResponseJson(ApiResponse::success(member_mcp_catalog_with(codegraph)))
}

#[cfg(test)]
mod member_mcp_catalog_tests {
    use super::*;

    #[test]
    fn catalog_uses_canonical_member_shape_and_builtin_definitions() {
        let catalog = serde_json::to_value(member_mcp_catalog_with(None)).expect("serialize MCP catalog");

        assert_eq!(catalog["servers_path"], json!(["mcpServers"]));
        assert_eq!(catalog["template"], json!({ "mcpServers": {} }));
        assert_eq!(catalog["servers"], json!({}));
        assert_eq!(
            catalog["preconfigured"]["playwright"],
            json!({
                "command": "npx",
                "args": ["@playwright/mcp@latest"]
            })
        );
        assert_eq!(
            catalog["preconfigured"]["meta"]["playwright"]["name"],
            "Playwright"
        );
    }
}

#[cfg(test)]
mod codegraph_catalog_tests {
    use super::*;

    #[test]
    fn detected_codegraph_joins_the_catalog_with_its_meta() {
        let server = json!({"command": "/x/node", "args": ["/x/codegraph.js", "serve", "--mcp"]});
        let catalog = serde_json::to_value(member_mcp_catalog_with(Some(server.clone())))
            .expect("serialize MCP catalog");
        assert_eq!(catalog["preconfigured"]["codegraph"], server);
        assert_eq!(
            catalog["preconfigured"]["meta"]["codegraph"]["name"],
            "CodeGraph"
        );
        let without = serde_json::to_value(member_mcp_catalog_with(None)).unwrap();
        assert!(without["preconfigured"].get("codegraph").is_none());
    }

    /// Run with `--ignored` to see what this machine detects.
    #[tokio::test]
    #[ignore]
    async fn print_detected_codegraph() {
        println!("{:#?}", detect_codegraph_server().await);
    }
}
