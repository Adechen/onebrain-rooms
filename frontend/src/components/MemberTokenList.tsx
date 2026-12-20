import React from 'react';
import type { MemberTokenEntry } from '../../../shared/types';
import { formatCompactNumber, formatNumber, formatPrice } from '@/lib/buildStatsUtils';

/** Members by what they used, most first. */
export function MemberTokenList({
  members,
  loading,
  t,
}: {
  members: MemberTokenEntry[];
  loading: boolean;
  t: (key: string, replacements?: Record<string, string | number>) => string;
}) {
  if (loading) {
    return (
      <div className="h-full min-h-0 space-y-2 overflow-hidden">
        {Array.from({ length: 3 }).map((_, index) => (
          <div key={index} className="h-8 animate-pulse rounded bg-[var(--surface-2)]" />
        ))}
      </div>
    );
  }
  if (members.length === 0) {
    return (
      <div className="flex h-full min-h-0 items-center justify-center rounded border border-[var(--hairline)] bg-[var(--surface-1)] px-3 text-center text-[12px] text-[var(--ink-subtle)]">
        {t('buildStats.empty.noTokenData')}
      </div>
    );
  }
  const most = Math.max(1, ...members.map((member) => Number(member.total_tokens)));
  const inferred = members.some((member) => Number(member.inferred_run_count) > 0);
  const list = (
    <ol
      className="min-h-0 flex-1 space-y-2 overflow-y-auto pr-1"
      aria-label={t('buildStats.memberTokens')}
    >
      {members.map((member) => {
        const total = Number(member.total_tokens);
        return (
          <li key={member.agent_name ?? ''} className="px-2 py-1">
            <div className="flex items-center justify-between gap-3 text-[12px]">
              <span className="min-w-0 flex-1 truncate text-[var(--ink-muted)]">
                {member.agent_name ?? t('buildStats.memberTokens.removed')}
              </span>
              <span
                className="inline-flex shrink-0 items-baseline gap-2 font-mono"
                title={`${formatNumber(total)} ${t('buildStats.tokens')}`}
              >
                <span className="text-[var(--ink-tertiary)]">
                  {t('buildStats.memberTokens.runs', {
                    count: formatNumber(Number(member.run_count)),
                  })}
                </span>
                <span className="font-medium text-[var(--ink)]">
                  {formatPrice(member.estimated_cost)}
                </span>
                <span className="text-[var(--ink-subtle)]">
                  {Number(member.inferred_run_count) > 0 && '≈'}
                  {formatCompactNumber(total)}
                </span>
              </span>
            </div>
            <div className="h-1.5 overflow-hidden rounded-sm bg-[var(--surface-2)]">
              <div
                className="h-full rounded-sm bg-[var(--primary)]"
                style={{ width: `${Math.max(4, (total / most) * 100)}%` }}
              />
            </div>
          </li>
        );
      })}
    </ol>
  );
  return (
    <div className="flex h-full min-h-0 flex-col gap-1">
      {list}
      {inferred && (
        <p className="shrink-0 px-2 text-[11px] text-[var(--ink-tertiary)]">
          {t('buildStats.memberTokens.inferred')}
        </p>
      )}
    </div>
  );
}
