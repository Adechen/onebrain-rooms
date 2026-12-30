import type { WorkListItem } from '../../../shared/types';

/** Counts for the header; `remaining` is what an agent can still work on. */
export function workListProgress(items: Pick<WorkListItem, 'status'>[]) {
  const count = (status: string) => items.filter((item) => item.status === status).length;
  const done = count('done');
  const blocked = count('blocked');
  return { total: items.length, done, blocked, remaining: items.length - done - blocked };
}

/** The item without Markdown bold and code marks, which would show literally. */
export function plainItemText(text: string): string {
  return text.replace(/\*\*(.+?)\*\*/g, '$1').replace(/`([^`]+)`/g, '$1');
}
