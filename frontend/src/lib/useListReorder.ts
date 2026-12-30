import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';

/** How far the pointer moves before a press counts as a drag, not a click. */
const DRAG_START_PX = 6;
/** Dragging this close to the list's edge scrolls it. */
const EDGE_PX = 28;
const EDGE_STEP_PX = 14;

/** Put the items named by `ids` in that order, in the places they take up now. */
export function applyOrder<T extends { id: string }>(items: readonly T[], ids: readonly string[]): T[] {
  const byId = new Map(items.map((item) => [item.id, item]));
  const queue = ids.filter((id) => byId.has(id));
  const moving = new Set(queue);
  let next = 0;
  return items.map((item) => (moving.has(item.id) ? byId.get(queue[next++])! : item));
}

export function moveId(ids: readonly string[], id: string, to: number): string[] {
  const rest = ids.filter((other) => other !== id);
  rest.splice(to, 0, id);
  return rest;
}

/**
 * Reorder a list by dragging its rows with a mouse or pen, or with
 * Alt+Up/Down. Pointer events rather than HTML drag and drop, which the
 * desktop webview takes over for dropped files. A finger keeps scrolling.
 *
 * The scrolling element carries `data-reorder-list`, each row
 * `data-reorder-id`. A row stays within its own group.
 */
export function useListReorder({
  groups,
  disabled,
  onReorder,
}: {
  groups: string[][];
  disabled: boolean;
  onReorder: (ids: string[]) => void;
}) {
  const [drag, setDrag] = useState<{ id: string; ids: string[] } | null>(null);
  const cancelRef = useRef<(() => void) | null>(null);
  useEffect(() => () => cancelRef.current?.(), []);

  const groupOf = (id: string) => {
    const group = groups.find((ids) => ids.includes(id));
    return !disabled && group && group.length > 1 ? group : null;
  };

  const onPointerDown = (id: string, event: PointerEvent<HTMLElement>) => {
    const start = groupOf(id);
    const list = event.currentTarget.closest<HTMLElement>('[data-reorder-list]');
    // Ctrl+click opens the row's menu on a Mac.
    if (!start || !list || event.button !== 0 || event.ctrlKey || event.pointerType === 'touch') return;
    cancelRef.current?.();
    const startY = event.clientY;
    const pointerId = event.pointerId;
    let ids = start;
    let dragging = false;
    let cancelled = false;

    const onMove = (move: globalThis.PointerEvent) => {
      if (move.pointerId !== pointerId) return;
      // The release happened where this page could not see it.
      if (move.buttons === 0) {
        stop();
        return;
      }
      if (cancelled) return;
      if (!dragging && Math.abs(move.clientY - startY) < DRAG_START_PX) return;
      dragging = true;
      move.preventDefault();
      const from = ids.indexOf(id);
      let to = from;
      for (const row of list.querySelectorAll<HTMLElement>('[data-reorder-id]')) {
        const index = ids.indexOf(row.dataset.reorderId ?? '');
        if (index < 0 || index === from) continue;
        const rect = row.getBoundingClientRect();
        const middle = rect.top + rect.height / 2;
        // Past the middle of a neighbour, so rows do not flip back and forth.
        if (index < from && move.clientY < middle) to = Math.min(to, index);
        if (index > from && move.clientY > middle) to = Math.max(to, index);
      }
      if (to !== from) ids = moveId(ids, id, to);
      setDrag({ id, ids });
      const box = list.getBoundingClientRect();
      if (move.clientY < box.top + EDGE_PX) list.scrollTop -= EDGE_STEP_PX;
      else if (move.clientY > box.bottom - EDGE_PX) list.scrollTop += EDGE_STEP_PX;
    };
    const stop = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onCancel);
      window.removeEventListener('blur', stop);
      window.removeEventListener('keydown', onKey, true);
      cancelRef.current = null;
      setDrag(null);
    };
    const swallowClick = () => {
      // The release would otherwise open the chat that was dragged. Any later
      // click starts with a new press, which ends this; a timer could run out
      // before the click on a busy computer.
      const swallow = (click: MouseEvent) => {
        click.preventDefault();
        click.stopPropagation();
        end();
      };
      const end = () => {
        window.removeEventListener('click', swallow, true);
        window.removeEventListener('pointerdown', end, true);
        window.removeEventListener('keydown', end, true);
      };
      window.addEventListener('click', swallow, true);
      window.addEventListener('pointerdown', end, true);
      window.addEventListener('keydown', end, true);
    };
    const onUp = (up: globalThis.PointerEvent) => {
      if (up.pointerId !== pointerId) return;
      stop();
      if (!dragging) return;
      swallowClick();
      if (!cancelled && ids.some((other, index) => other !== start[index])) onReorder(ids);
    };
    const onCancel = (lost: globalThis.PointerEvent) => {
      if (lost.pointerId === pointerId) stop();
    };
    const onKey = (key: globalThis.KeyboardEvent) => {
      if (key.key !== 'Escape' || !dragging || cancelled) return;
      key.preventDefault();
      key.stopPropagation();
      // Keep listening until the release, whose click must not open the chat.
      cancelled = true;
      setDrag(null);
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onCancel);
    window.addEventListener('blur', stop);
    window.addEventListener('keydown', onKey, true);
    cancelRef.current = stop;
  };

  const onKeyDown = (id: string, event: KeyboardEvent<HTMLElement>) => {
    if (!event.altKey || (event.key !== 'ArrowUp' && event.key !== 'ArrowDown')) return;
    const ids = groupOf(id);
    if (!ids) return;
    event.preventDefault();
    const to = ids.indexOf(id) + (event.key === 'ArrowUp' ? -1 : 1);
    if (to < 0 || to >= ids.length) return;
    const row = event.currentTarget;
    onReorder(moveId(ids, id, to));
    // Moving the row in the page can drop its focus.
    window.setTimeout(() => row.focus(), 0);
  };

  return { draggingId: drag?.id ?? null, order: drag?.ids ?? null, onPointerDown, onKeyDown };
}
