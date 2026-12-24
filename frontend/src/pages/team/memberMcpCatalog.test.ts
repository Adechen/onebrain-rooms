import assert from "node:assert/strict";
import type { McpConfig } from "../../types";
import {
  configuredMemberMcpCatalogServerKeys,
  toggleMemberMcpCatalogServer,
} from "./memberMcpConfig";

const catalog: McpConfig = {
  servers: {},
  servers_path: ["mcpServers"],
  template: { mcpServers: {} },
  preconfigured: {
    playwright: {
      command: "npx",
      args: ["@playwright/mcp@latest"],
    },
    meta: {
      playwright: { name: "Playwright" },
    },
  },
  is_toml_config: false,
};

const empty = JSON.stringify({ mcpServers: {} }, null, 2);
const added = toggleMemberMcpCatalogServer(catalog, empty, "playwright");
assert.deepEqual(JSON.parse(added), {
  mcpServers: {
    playwright: {
      command: "npx",
      args: ["@playwright/mcp@latest"],
    },
  },
});
assert.deepEqual(configuredMemberMcpCatalogServerKeys(catalog, added), [
  "playwright",
]);

// Off keeps what the user typed into the entry, such as a key.
const withKey = JSON.stringify({
  mcpServers: {
    playwright: {
      command: "npx",
      args: ["@playwright/mcp@latest"],
      env: { API_KEY: "typed-by-user" },
    },
  },
});
const switchedOff = toggleMemberMcpCatalogServer(catalog, withKey, "playwright");
assert.deepEqual(JSON.parse(switchedOff), {
  mcpServers: {
    playwright: {
      command: "npx",
      args: ["@playwright/mcp@latest"],
      env: { API_KEY: "typed-by-user" },
      disabled: true,
    },
  },
});
assert.deepEqual(configuredMemberMcpCatalogServerKeys(catalog, switchedOff), []);

const switchedOn = toggleMemberMcpCatalogServer(catalog, switchedOff, "playwright");
assert.deepEqual(JSON.parse(switchedOn), JSON.parse(withKey));
assert.deepEqual(configuredMemberMcpCatalogServerKeys(catalog, switchedOn), [
  "playwright",
]);

// `"enabled": false` written by hand also reads as off, and on clears it.
const handOff = JSON.stringify({
  mcpServers: { playwright: { command: "npx", enabled: false } },
});
assert.deepEqual(configuredMemberMcpCatalogServerKeys(catalog, handOff), []);
assert.deepEqual(
  JSON.parse(toggleMemberMcpCatalogServer(catalog, handOff, "playwright")),
  { mcpServers: { playwright: { command: "npx" } } },
);

assert.throws(
  () => toggleMemberMcpCatalogServer(catalog, empty, "unknown"),
  /Unknown preconfigured server/u,
);

console.log("Member MCP catalog tests passed.");
