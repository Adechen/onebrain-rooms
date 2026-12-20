import type { StopTarget } from './stopTargets';

/** An unread reminder that a run has shown no progress for a while. */
export interface StalledRun extends StopTarget {
  itemId: string;
  title: string;
  body: string | null;
}

/** The reminders about runs that are still going, one per run, newest first. */
export const stalledRuns = (
  items: readonly {
    id: string;
    kind: string;
    source_id: string | null;
    title: string;
    body: string | null;
  }[],
  targets: readonly StopTarget[],
): StalledRun[] => {
  const seen = new Set<string>();
  return items.flatMap((item) => {
    const target = targets.find(({ runId }) => runId === item.source_id);
    if (item.kind !== 'chat_agent_stalled' || !target || seen.has(target.runId)) return [];
    seen.add(target.runId);
    return [{ ...target, itemId: item.id, title: item.title, body: item.body }];
  });
};
