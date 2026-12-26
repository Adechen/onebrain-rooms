import { useEffect, useState } from 'react';
import { listMcpSecretNames, removeMcpSecret, saveMcpSecret } from '@/lib/mcpSecretsApi';
import {
  activeMemberMcpServerKeys,
  configuredMemberMcpCatalogServerKeys,
  memberMcpNeedsKey,
  memberMcpServersNeedingKey,
  memberMcpSharedKeyServers,
  toggleMemberMcpCatalogServer,
} from '@/pages/team/memberMcpConfig';
import type { JsonValue, McpConfig } from '@/types';

/** What the catalog puts where the user's own key belongs. */
const KEY_PLACEHOLDER = 'YOUR_API_KEY';

type ServerMeta = { name?: string; description?: string };
type Translate = (key: string, replacements?: Record<string, string | number>) => string;

/** Names the server can save a shared key under. */
const SHAREABLE_NAME = /^[A-Za-z0-9._-]{1,64}$/;

/**
 * The key one server needs, shared by every member that turns it on: typed
 * once here, kept apart from the member's settings, never shown again.
 */
function SharedKeyRow({ name, label, saved, disabled, onSaved, t }: {
  name: string;
  label: string;
  saved: boolean;
  disabled: boolean;
  onSaved: (saved: boolean) => void;
  t: Translate;
}) {
  const [value, setValue] = useState('');
  const [replacing, setReplacing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (action: () => Promise<void>, nowSaved: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await action();
      setValue('');
      setReplacing(false);
      onSaved(nowSaved);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const canSave = !disabled && !busy && !!value.trim();
  const save = () => {
    if (canSave) void run(() => saveMcpSecret(name, value), true);
  };

  return (
    <div className="ui-mcp-key" aria-label={t('teamPage.mcp.sharedKey.label', { name: label })}>
      {saved && !replacing ? (
        <>
          <p className="ui-mcp-note">{t('teamPage.mcp.sharedKey.saved', { name: label })}</p>
          <span className="ui-failover-actions">
            <button type="button" disabled={disabled || busy} onClick={() => setReplacing(true)}>
              {t('teamPage.mcp.sharedKey.replace')}
            </button>
            <button type="button" disabled={disabled || busy} onClick={() => void run(() => removeMcpSecret(name), false)}>
              {t('teamPage.mcp.sharedKey.remove')}
            </button>
          </span>
        </>
      ) : (
        <>
          <p className="ui-mcp-note">{t('teamPage.mcp.sharedKey.hint', { name: label })}</p>
          <span className="ui-mcp-key-input">
            <input
              type="password"
              autoComplete="off"
              aria-label={t('teamPage.mcp.sharedKey.label', { name: label })}
              placeholder={t('teamPage.mcp.sharedKey.placeholder')}
              value={value}
              disabled={disabled || busy}
              onChange={event => setValue(event.target.value)}
              onKeyDown={event => {
                // The sheet around is a form: Enter would close it unsaved.
                if (event.key !== 'Enter' || event.nativeEvent.isComposing) return;
                event.preventDefault();
                event.stopPropagation();
                save();
              }}
            />
            <button type="button" className="ui-failover-add" disabled={!canSave} onClick={save}>
              {t('teamPage.mcp.sharedKey.save')}
            </button>
            {saved && (
              <button
                type="button"
                className="ui-failover-add"
                disabled={busy}
                onClick={() => { setValue(''); setReplacing(false); setError(null); }}
              >
                {t('teamPage.mcp.sharedKey.cancel')}
              </button>
            )}
          </span>
        </>
      )}
      {error && <p role="alert" className="ui-mcp-error">{t('teamPage.mcp.sharedKey.error', { error })}</p>}
    </div>
  );
}

/**
 * The MCP servers one member starts with: a switch per built-in server, and
 * the JSON behind them for servers of the user's own.
 */
export function MemberMcpServers({ catalog, catalogError, json, error, disabled, onChange, t, sharedKeyNames }: {
  catalog: McpConfig | null;
  catalogError: string | null;
  json: string;
  /** Why `json` cannot be used; the switches wait until it is fixed. */
  error: string | null;
  disabled: boolean;
  onChange: (json: string) => void;
  t: Translate;
  /** The shared keys already saved; read from the server when not given. */
  sharedKeyNames?: string[];
}) {
  // `null` until the saved keys are known, so a key that is already saved is
  // not reported missing while they load.
  const [savedKeys, setSavedKeys] = useState<string[] | null>(sharedKeyNames ?? null);
  useEffect(() => {
    if (sharedKeyNames) return;
    let alive = true;
    listMcpSecretNames()
      .then(names => alive && setSavedKeys(names))
      .catch(() => alive && setSavedKeys([]));
    return () => { alive = false; };
  }, [sharedKeyNames]);
  const preconfigured = (catalog?.preconfigured ?? {}) as Record<string, JsonValue>;
  const needingKey = memberMcpServersNeedingKey(json, KEY_PLACEHOLDER);
  // Only an unchanged built-in server is given a shared key, as the server
  // decides; an edited one waits for a key typed into it.
  const shareable = memberMcpSharedKeyServers(catalog, json, KEY_PLACEHOLDER).filter(key =>
    SHAREABLE_NAME.test(key),
  );
  // Half-typed JSON lists no servers, so it is checked as text.
  // Whether a shared key covers a server is only known once both the catalog
  // and the saved keys have loaded.
  const keysKnown = savedKeys !== null && (catalog !== null || !!catalogError);
  const stillWaiting = needingKey.length > 0
    ? keysKnown && needingKey.some(key => !(shareable.includes(key) && savedKeys.includes(key)))
    : memberMcpNeedsKey(json, KEY_PLACEHOLDER);
  const meta = (preconfigured.meta ?? {}) as Record<string, ServerMeta | undefined>;
  const enabled = configuredMemberMcpCatalogServerKeys(catalog, json);
  // The catalog's own text is English only; `t` returns the key when it has none.
  const describe = (key: string) => {
    const descKey = `teamPage.mcp.serverDesc.${key}`;
    const translated = t(descKey);
    return translated === descKey ? meta[key]?.description : translated;
  };

  const active = activeMemberMcpServerKeys(json);
  const activeNames = active.map(key => meta[key]?.name || key);
  // Folded by default, like the skills list. Anything the user has to fix
  // opens it: a missing key, JSON that does not parse, or no catalog.
  const needsAttention = stillWaiting || !!error || !!catalogError;

  return (
    <section className="ui-failover-box" aria-label={t('teamPage.mcp.title')}>
      <div className="ui-failover-head"><span>{t('teamPage.mcp.title')}</span></div>
      <details className="ui-skill-list" open={needsAttention}>
      <summary>
        {t('teamPage.mcp.summary', { count: active.length })}
        {activeNames.length > 0 && <small>{activeNames.join(', ')}</small>}
      </summary>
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
      {shareable.map(key => (
        <SharedKeyRow
          key={key}
          name={key}
          label={meta[key]?.name || key}
          saved={!!savedKeys?.includes(key)}
          disabled={disabled}
          onSaved={saved => setSavedKeys(names =>
            saved ? [...new Set([...(names ?? []), key])] : (names ?? []).filter(name => name !== key))}
          t={t}
        />
      ))}
      {stillWaiting && (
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
      </details>
    </section>
  );
}
