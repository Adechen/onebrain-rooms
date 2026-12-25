import { McpConfigStrategyGeneral } from "@/lib/mcpConfigStrategy";
import type { JsonValue, McpConfig } from "@/types";
import type {
  MemberExecutionConfig,
  UpdateProjectMemberRequest,
} from "../../../../shared/types";

// Canonical adapter-neutral member MCP layout: servers live under the single
// `mcpServers` key. The editor strategy only needs the path — there is no
// vendor template or preconfigured gallery for member-scoped config.
const MEMBER_MCP_STRATEGY_CONFIG: McpConfig = {
  servers_path: ["mcpServers"],
  template: {},
  servers: {},
  preconfigured: {},
  is_toml_config: false,
};

export type MemberMcpSource = {
  id: string;
  execution_config?: MemberExecutionConfig | null;
};

const parseMemberMcpDocument = (json: string): JsonValue =>
  json.trim() ? (JSON.parse(json) as JsonValue) : { mcpServers: {} };

/**
 * Serialize the member's canonical MCP config for the editor. Both an absent
 * config (legacy member) and an explicit empty config render as
 * `{ "mcpServers": {} }`.
 */
export const memberMcpServersJson = (member: MemberMcpSource): string => {
  const servers = (member.execution_config?.mcp?.mcpServers ??
    {}) as JsonValue;
  return JSON.stringify({ mcpServers: servers }, null, 2);
};

/**
 * Parse and validate editor JSON into the canonical servers map. An empty
 * document is treated as an explicit empty server set. Throws `SyntaxError`
 * for malformed JSON and `Error` with a path-only message for shape issues;
 * neither ever contains config values.
 */
export const parseMemberMcpServers = (
  json: string,
): Record<string, JsonValue> => {
  const parsed = parseMemberMcpDocument(json);
  McpConfigStrategyGeneral.validateFullConfig(
    MEMBER_MCP_STRATEGY_CONFIG,
    parsed,
  );
  return McpConfigStrategyGeneral.extractServersForApi(
    MEMBER_MCP_STRATEGY_CONFIG,
    parsed,
  );
};

const isServerObject = (
  value: JsonValue | undefined,
): value is Record<string, JsonValue> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** The same rule the backend uses: a server runs unless it is switched off. */
const serverSwitchedOn = (server: JsonValue | undefined): boolean =>
  !isServerObject(server) ||
  (server.enabled !== false && server.disabled !== true);

const memberServers = (
  document: JsonValue,
): Record<string, JsonValue> | null => {
  if (!isServerObject(document)) return null;
  const servers = document.mcpServers;
  return isServerObject(servers) ? servers : null;
};

export const configuredMemberMcpCatalogServerKeys = (
  catalog: McpConfig | null,
  json: string,
): string[] => {
  if (!catalog) return [];
  try {
    const document = parseMemberMcpDocument(json);
    const servers = memberServers(document);
    return McpConfigStrategyGeneral.configuredServerKeys(
      catalog,
      document,
    ).filter((key) => serverSwitchedOn(servers?.[key]));
  } catch {
    return [];
  }
};

/**
 * Whether a server that will run still holds `placeholder` where the user's
 * own key belongs. A switched-off server keeps its entry, placeholder and
 * all, but needs no key until it is switched back on. JSON that does not
 * parse is checked as text, so the hint does not vanish while it is edited.
 */
export const memberMcpNeedsKey = (json: string, placeholder: string): boolean => {
  try {
    const servers = memberServers(parseMemberMcpDocument(json));
    if (!servers) return json.includes(placeholder);
    return Object.values(servers).some(
      (server) =>
        serverSwitchedOn(server) && JSON.stringify(server).includes(placeholder),
    );
  } catch {
    return json.includes(placeholder);
  }
};

/**
 * The switched-on servers whose settings still hold the placeholder, so a key
 * shared under the server's name would fill them in.
 */
export const memberMcpServersNeedingKey = (json: string, placeholder: string): string[] => {
  try {
    const servers = memberServers(parseMemberMcpDocument(json));
    if (!servers) return [];
    return Object.entries(servers)
      .filter(([, server]) => serverSwitchedOn(server) && JSON.stringify(server).includes(placeholder))
      .map(([name]) => name);
  } catch {
    return [];
  }
};

/**
 * Switch a built-in server on or off. Off keeps the entry, with the key the
 * user typed into it, and only marks it `disabled`; on clears that mark, or
 * adds the catalog entry when the member has none yet.
 */
export const toggleMemberMcpCatalogServer = (
  catalog: McpConfig,
  json: string,
  serverKey: string,
): string => {
  const current = parseMemberMcpDocument(json);
  const present = McpConfigStrategyGeneral.hasPreconfiguredInConfig(
    catalog,
    current,
    serverKey,
  );
  const updated = JSON.parse(JSON.stringify(current)) as JsonValue;
  const entry = memberServers(updated)?.[serverKey];
  if (present && isServerObject(entry)) {
    if (serverSwitchedOn(entry)) {
      entry.disabled = true;
    } else {
      delete entry.disabled;
      delete entry.enabled;
    }
    return JSON.stringify(updated, null, 2);
  }
  const next = present
    ? McpConfigStrategyGeneral.removePreconfiguredFromConfig(
        catalog,
        current,
        serverKey,
      )
    : McpConfigStrategyGeneral.addPreconfiguredToConfig(
        catalog,
        current,
        serverKey,
      );
  return JSON.stringify(next, null, 2);
};

/**
 * Build the project-member update that persists `servers`. The rest of the
 * execution config is copied from the current member snapshot because the
 * backend replaces `execution_config` wholesale.
 */
export const buildMemberMcpUpdate = (
  member: MemberMcpSource,
  servers: Record<string, JsonValue>,
): UpdateProjectMemberRequest => ({
  role: null,
  display_order: null,
  default_workspace_path: null,
  is_default: null,
  allowed_skill_ids: null,
  execution_config: {
    ...member.execution_config,
    mcp: { mcpServers: servers },
  },
});

/**
 * Present an MCP save/validation error without leaking secrets. Backend
 * member MCP errors only name the member, server and field — never values —
 * so anything that looks like raw JSON (e.g. an echoed request body) is
 * refused and replaced with the generic fallback.
 */
export const presentMemberMcpError = (
  err: unknown,
  invalidJsonMessage: string,
  fallbackMessage: string,
): string => {
  if (err instanceof SyntaxError) return invalidJsonMessage;
  if (!(err instanceof Error)) return fallbackMessage;
  if (/[{}]/u.test(err.message)) return fallbackMessage;
  return err.message;
};
