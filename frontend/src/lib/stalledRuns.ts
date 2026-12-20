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

/** A reminder about a workflow run, which shows no running message in the chat. */
export interface StalledWorkflow {
  itemId: string;
  title: string;
  body: string | null;
  /** The step to interrupt; none while a plan is written, which cannot be stopped. */
  stepId: string | null;
}

/**
 * The reminders about a chat's workflow runs. The server takes a reminder back
 * when its run moves on or ends, so every unread one still holds.
 */
export const stalledWorkflows = (
  items: readonly {
    id: string;
    session_id: string | null;
    source_type: string;
    source_id: string | null;
    title: string;
    body: string | null;
  }[],
  sessionId: string,
): StalledWorkflow[] =>
  items.flatMap(({ id, session_id, source_type, source_id, title, body }) => {
    const isStep = source_type === 'workflow_step_stall';
    if (session_id !== sessionId || (!isStep && source_type !== 'workflow_plan_stall')) return [];
    return [{ itemId: id, title, body, stepId: isStep ? source_id : null }];
  });
