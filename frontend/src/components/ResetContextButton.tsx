import { useState } from 'react';
import { sessionAgentsApi } from '@/lib/api';
import type { Member } from '@/types';

/**
 * "Reset context": the member's next run starts a fresh CLI session instead
 * of resuming its long one, so it is faster and lighter. The chat stays, and
 * the member is handed its own last conclusion and files. Asks for a second
 * click.
 */
export function ResetContextButton({ sessionId, member, showName = false, className, onReset, onDone, t }: {
  sessionId: string | null;
  member: Member;
  /** Say whose context it is, where several members share one notice. */
  showName?: boolean;
  className: string;
  onReset: () => void;
  onDone: (message: string, tone?: 'error') => void;
  t: (key: string, replacements?: Record<string, string | number>) => string;
}) {
  const [armed, setArmed] = useState(false);
  const [busy, setBusy] = useState(false);
  if (!sessionId) return null;
  const running = member.status === 'run';
  const name = member.name.replace(/^@/, '');
  const idleLabel = showName ? t('context.resetNamed', { name }) : t('context.reset');
  const reset = async () => {
    setArmed(false);
    setBusy(true);
    try {
      await sessionAgentsApi.resetContext(sessionId, member.id);
      onDone(t('context.resetDone', { name }));
    } catch (err) {
      const conflict = (err as { status?: number } | null)?.status === 409;
      onDone(conflict ? t('context.resetRunning') : err instanceof Error ? err.message : String(err), 'error');
    } finally {
      setBusy(false);
      // Also after a refusal: the member's state here was out of date.
      onReset();
    }
  };
  return (
    <button
      type="button"
      className={className}
      disabled={busy || running}
      title={t(running ? 'context.resetRunning' : 'context.resetHint')}
      onMouseLeave={() => setArmed(false)}
      onBlur={() => setArmed(false)}
      onClick={() => { if (armed) void reset(); else setArmed(true); }}
    >
      {busy ? t('context.resetting') : armed ? t('context.resetConfirm') : idleLabel}
    </button>
  );
}
