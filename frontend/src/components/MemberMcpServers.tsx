import {
  configuredMemberMcpCatalogServerKeys,
  memberMcpNeedsKey,
  toggleMemberMcpCatalogServer,
} from '@/pages/team/memberMcpConfig';
import type { JsonValue, McpConfig } from '@/types';

/** What the catalog puts where the user's own key belongs. */
const KEY_PLACEHOLDER = 'YOUR_API_KEY';

type ServerMeta = { name?: string; description?: string };

/**
 * The MCP servers one member starts with: a switch per built-in server, and
 * the JSON behind them for servers of the user's own.
 */
export function MemberMcpServers({ catalog, catalogError, json, error, disabled, onChange, t }: {
  catalog: McpConfig | null;
  catalogError: string | null;
  json: string;
  /** Why `json` cannot be used; the switches wait until it is fixed. */
  error: string | null;
  disabled: boolean;
  onChange: (json: string) => void;
  t: (key: string, replacements?: Record<string, string | number>) => string;
}) {
  const preconfigured = (catalog?.preconfigured ?? {}) as Record<string, JsonValue>;
  const meta = (preconfigured.meta ?? {}) as Record<string, ServerMeta | undefined>;
  const enabled = configuredMemberMcpCatalogServerKeys(catalog, json);
  // The catalog's own text is English only; `t` returns the key when it has none.
  const describe = (key: string) => {
    const descKey = `teamPage.mcp.serverDesc.${key}`;
    const translated = t(descKey);
    return translated === descKey ? meta[key]?.description : translated;
  };

  return (
    <section className="ui-failover-box" aria-label={t('teamPage.mcp.title')}>
      <div className="ui-failover-head"><span>{t('teamPage.mcp.title')}</span></div>
      <p className="ui-mcp-note">{t('teamPage.mcp.switchHint')}</p>
      {catalogError ? (
        <p role="alert" className="ui-mcp-error">{t('teamPage.error.mcpCatalogUnavailable', { error: catalogError })}</p>
      ) : !catalog ? (
        <p role="status" className="ui-mcp-note">{t('teamPage.mcp.builtinLoading')}</p>
      ) : Object.keys(preconfigured).filter(key => key !== 'meta').map(key => (
        <label key={key} className="ui-mcp-row">
          <input
            type="checkbox"
            role="switch"
            checked={enabled.includes(key)}
            disabled={disabled || !!error}
            onChange={() => onChange(toggleMemberMcpCatalogServer(catalog, json, key))}
          />
          <span>
            {meta[key]?.name || key}
            {describe(key) && <small>{describe(key)}</small>}
          </span>
        </label>
      ))}
      {memberMcpNeedsKey(json, KEY_PLACEHOLDER) && (
        <p className="ui-mcp-note">{t('teamPage.mcp.needsKey', { placeholder: KEY_PLACEHOLDER })}</p>
      )}
      <details>
        <summary>{t('teamPage.mcp.advanced')}</summary>
        <textarea
          aria-label={t('teamPage.mcp.advanced')}
          value={json}
          disabled={disabled}
          rows={8}
          spellCheck={false}
          onChange={event => onChange(event.target.value)}
        />
      </details>
      {error && <p role="alert" className="ui-mcp-error">{t('teamPage.mcp.error', { error })}</p>}
    </section>
  );
}
