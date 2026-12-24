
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

async fn get_member_mcp_catalog() -> ResponseJson<ApiResponse<McpConfig>> {
    let codegraph = services::services::code_index::detect_server().await;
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
                "args": ["-y", "@playwright/mcp@latest", "--isolated"]
            })
        );
        assert_eq!(
            catalog["preconfigured"]["meta"]["playwright"]["name"],
            "Playwright"
        );
    }

    #[test]
    fn catalog_offers_the_users_own_chrome_and_anytype() {
        let catalog = serde_json::to_value(member_mcp_catalog_with(None)).expect("serialize MCP catalog");
        let servers = &catalog["preconfigured"];

        // The open Chrome with its sign-ins, not a fresh profile.
        let chrome: Vec<&str> = servers["chrome"]["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(chrome.contains(&"--autoConnect"));
        assert!(!chrome.contains(&"--isolated"));
        // Pages of a signed-in browser stay private: no usage reports, and no
        // page addresses sent to Google's CrUX by the performance tools.
        assert!(chrome.contains(&"--no-usage-statistics"));
        assert!(chrome.contains(&"--no-performance-crux"));

        // The key stays a placeholder the user replaces, inside valid JSON.
        assert_eq!(servers["anytype"]["command"], "npx");
        let headers: Value = serde_json::from_str(
            servers["anytype"]["env"]["OPENAPI_MCP_HEADERS"]
                .as_str()
                .unwrap(),
        )
        .expect("headers are JSON");
        assert_eq!(headers["Authorization"], "Bearer YOUR_API_KEY");
        assert!(headers["Anytype-Version"].is_string());

        for key in ["chrome", "anytype"] {
            assert!(servers["meta"][key]["name"].is_string(), "{key}");
        }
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
        println!("{:#?}", services::services::code_index::detect_server().await);
    }
}
