import type { BoardCommits, BoardGroup, WorkBoard } from '../../../shared/types';
import { plainItemText } from './workList';

type Translate = (key: string, params?: Record<string, string | number>) => string;

export const BOARD_COLUMNS = ['needsYou', 'running', 'inReview', 'passed', 'results'] as const;
export type BoardColumn = (typeof BOARD_COLUMNS)[number];

export interface BoardLine {
  key: string;
  text: string;
  /** Smaller, below the text. */
  note?: string;
  alert?: boolean;
}

/** One chat's entries in one column. */
export interface BoardCard {
  group: BoardGroup;
  lines: BoardLine[];
  /** Entries that are not listed. */
  hidden: number;
}

const TODO_TEXTS = new Set([
  'workflow_input',
  'workflow_confirmation',
  'workflow_approval',
  'workflow_permission',
  'workflow_review',
  'executor_approval',
  'chat_agent_failed',
  'chat_mention_failed',
  'workflow_execution_failed',
  'worktree_conflict',
  'worktree_cleanup_failed',
]);
const MAX_LINES = 5;

const bareName = (name: string) => name.replace(/^@/, '');

/** "5m", in the words the notification list uses. */
export function elapsed(since: string, now: number, t: Translate): string {
  const minutes = Math.floor(Math.max(0, now - Date.parse(since)) / 60_000);
  if (Number.isNaN(minutes)) return '';
  if (minutes < 1) return t('sidebar.inbox.time.now');
  if (minutes < 60) return t('sidebar.inbox.time.minutes', { count: minutes });
  const hours = Math.floor(minutes / 60);
  return hours < 24
    ? t('sidebar.inbox.time.hours', { count: hours })
    : t('sidebar.inbox.time.days', { count: Math.floor(hours / 24) });
}

function needsYou(group: BoardGroup, blocked: string[], now: number, t: Translate): BoardLine[] {
  const lines: BoardLine[] = [];
  // What a workflow asks is among the to-dos, each question on its own.
  if (['paused', 'failed'].includes(group.workflow)) {
    lines.push({
      key: 'workflow',
      text: t(`board.workflow.${group.workflow}`),
      alert: group.workflow === 'failed',
    });
  }
  // The notice says which tool; without one, at least name the member.
  if (!group.todos.some((todo) => todo.kind === 'executor_approval')) {
    for (const member of group.working) {
      if (member.state !== 'waitingapproval') continue;
      const name = bareName(member.name);
      lines.push({ key: `approval-${name}`, text: t('board.member.approval', { name }) });
    }
  }
  for (const todo of group.todos) {
    const text = TODO_TEXTS.has(todo.kind) ? t(`board.todo.${todo.kind}`) : todo.title;
    lines.push({
      key: todo.id,
      text: `${text} · ${elapsed(todo.created_at, now, t)}`,
      note: todo.body ?? undefined,
      alert: /failed|conflict/.test(todo.kind),
    });
  }
  blocked.forEach((item, index) => {
    lines.push({
      key: `item-${index}`,
      text: plainItemText(item),
      note: t('board.todo.list_item'),
    });
  });
  return lines;
}

function running(group: BoardGroup, now: number, t: Translate): BoardLine[] {
  const lines: BoardLine[] = group.working
    .filter((member) => member.state !== 'waitingapproval')
    .map((member) => ({
      key: member.name,
      text: bareName(member.name),
      note:
        member.state === 'stopping'
          ? t('board.member.stopping')
          : member.since
            ? elapsed(member.since, now, t)
            : undefined,
    }));
  // A workflow held up only by the user is not running.
  const asksUser = group.todos.some(
    (todo) => todo.kind.startsWith('workflow_') && todo.kind !== 'workflow_execution_failed',
  );
  if (
    group.workflow === 'running' ||
    (['reviewing', 'waiting'].includes(group.workflow) && !asksUser)
  ) {
    lines.push({ key: 'workflow', text: t('board.workflow.running') });
  }
  return lines;
}

function commitLines(commits: BoardCommits, t: Translate): BoardLine[] {
  return commits.commits.map((commit) => ({
    key: commit.sha,
    text: commit.subject,
    note:
      commit.status === 'passed'
        ? commit.sha.slice(0, 7)
        : `${commit.sha.slice(0, 7)} · ${t(`board.commit.${commit.status}`, {
            names: commit.reviewers.map(bareName).join(', '),
          })}`,
    alert: commit.status === 'changes_requested',
  }));
}

/** The cards of each column, chats in the order of the chat list. */
export function boardCards(
  board: WorkBoard,
  now: number,
  t: Translate,
): Record<BoardColumn, BoardCard[]> {
  const columns: Record<BoardColumn, BoardCard[]> = {
    needsYou: [],
    running: [],
    inReview: [],
    passed: [],
    results: [],
  };
  const add = (column: BoardColumn, group: BoardGroup, lines: BoardLine[], total = lines.length) => {
    if (total === 0) return;
    const shown = lines.slice(0, MAX_LINES);
    columns[column].push({ group, lines: shown, hidden: total - shown.length });
  };
  for (const group of board.groups) {
    // Chats sharing one list are asked once, in the first of them.
    const blocked = board.work_lists
      .filter((list) => list.session_ids[0] === group.session_id)
      .flatMap((list) => list.blocked);
    add('needsYou', group, needsYou(group, blocked, now, t));
    add('running', group, running(group, now, t));
    if (group.commits_unknown) {
      add('inReview', group, [{ key: 'unknown', text: t('board.commit.unknown'), alert: true }]);
    } else {
      add('inReview', group, commitLines(group.in_review, t), group.in_review.total);
    }
    add('passed', group, commitLines(group.passed, t), group.passed.total);
    add(
      'results',
      group,
      group.results.map((result) => ({
        key: result.id,
        text: plainItemText(result.text),
        note: [result.member && bareName(result.member), elapsed(result.created_at, now, t)]
          .filter(Boolean)
          .join(' · '),
      })),
    );
  }
  return columns;
}

/** Everything in a column, listed or not. */
export const countEntries = (cards: BoardCard[]): number =>
  cards.reduce((sum, card) => sum + card.lines.length + card.hidden, 0);
