import assert from 'node:assert/strict';
import { contextUsageFromMeta, formatTokenUsage, summarizeTokenUsage } from './tokenUsage';

// Claude Code reports cache reads separately from input.
const claude = summarizeTokenUsage({
  token_usage: { runtime_agent: 'claude_code', input_tokens: 3000, cache_read_tokens: 17000, output_tokens: 900 },
});
assert.deepEqual(claude, { freshInput: 3000, cachedInput: 17000, output: 900, cacheHitRate: 0.85, estimated: false });
assert.equal(formatTokenUsage(claude!), 'input 3.0k · cached 17k (85%) · output 900');

// Codex includes cached tokens in input.
const codex = summarizeTokenUsage({
  token_usage: { runtime_agent: 'codex', input_tokens: 20000, cache_read_tokens: 15000, output_tokens: 1200 },
});
assert.equal(codex!.freshInput, 5000);
assert.equal(codex!.cacheHitRate, 0.75);

// Missing data stays unknown instead of becoming a fake 0%.
assert.equal(summarizeTokenUsage({}), null);
assert.equal(summarizeTokenUsage({ token_usage: { output_tokens: 10 } })!.cacheHitRate, null);
assert.match(
  formatTokenUsage(summarizeTokenUsage({ token_usage: { input_tokens: 100, output_tokens: 5, is_estimated: true } })!),
  /^≈ /,
);

assert.deepEqual(
  contextUsageFromMeta({ token_usage: { context_tokens: 95_000, model_context_window: 1_000_000 } }),
  { used: 95_000, window: 1_000_000 },
);
assert.deepEqual(
  contextUsageFromMeta({ token_usage: { context_tokens: 95_000, model_context_window: 258_400, runtime_thread_id: 't1' } }),
  { used: 95_000, window: 258_400, sessionId: 't1' },
);
// Older runs and runtimes that do not say how large the window is.
assert.equal(contextUsageFromMeta({ token_usage: { model_context_window: 1_000_000 } }), null);
assert.equal(contextUsageFromMeta({ token_usage: { context_tokens: 95_000, model_context_window: 0 } }), null);
assert.equal(contextUsageFromMeta(null), null);

console.log('tokenUsage tests passed');
