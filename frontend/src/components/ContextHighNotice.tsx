import { useState } from 'react';
import { formatCompactNumber } from '@/lib/buildStatsUtils';
import { dismissContextReminders, dismissedContextReminders, highContextMembers } from '@/lib/contextUsage';
import type { Member, Message } from '@/types';
import { ResetContextButton } from './ResetContextButton';

/**
 * One line above the composer for all members whose context has grown large.
 * It wakes nobody, and once dismissed stays away for that CLI session.
 */
export function ContextHighNotice({ sessionId, members, messages, onReset, onDone, t }: {
  sessionId: string;
  members: Member[];
  messages: Message[];
  onReset: () => void;
  onDone: (message: string, tone?: 'error') => void;
  t: (key: string, replacements?: Record<string, string | number>) => string;
}) {
  const [dismissed, setDismissed] = useState(dismissedContextReminders);
  const high = highContextMembers(members, messages, dismissed);
  if (high.length === 0) return null;
  const list = high
    .map(({ member, usage }) => `${member.name.replace(/^@/, '')} (${formatCompactNumber(usage.used)})`)
    .join(', ');
  return (
    <div role="status" className="ui-stalled-run">
      <p><strong>{t('context.highTitle', { members: list })}</strong><span>{t('context.highBody')}</span></p>
      <div>
        {high.map(({ member }) => (
          <ResetContextButton
            key={member.id}
            sessionId={sessionId}
            member={member}
            showName={high.length > 1}
            className="ui-keep-waiting"
            onReset={onReset}
            onDone={onDone}
            t={t}
          />
        ))}
        <button type="button" className="ui-keep-waiting"
          onClick={() => setDismissed(dismissContextReminders(high.map(({ member }) => member.agentSessionId ?? '')))}>
          {t('context.dismiss')}
        </button>
      </div>
    </div>
  );
}
