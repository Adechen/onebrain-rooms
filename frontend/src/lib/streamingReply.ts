// =============================================================================
// Reply text from a structured reply that is still streaming
// -----------------------------------------------------------------------------
// Members answer in the OpenTeams JSON-array protocol
// ([{"type":"send","to":"you","content":"..."}, ...]). Once the array is
// complete, parseStructuredAgentReply turns it into the reply body. While it
// streams the JSON is incomplete, so the raw text, with its brackets, keys and
// \n escapes, used to show until the run ended and then snap into place.
//
// This reads the incomplete array as far as it goes and returns what the
// finished reply will show: the `send` contents so far, unescaped, the last
// one possibly cut mid-sentence. Pure; safe to call on every render.
// =============================================================================

import { CONTENT_ALIASES } from './parseStructuredReply';

type PartialValue = { value: string; complete: boolean };
type PartialItem = Record<string, PartialValue>;

const ESCAPES: Record<string, string> = {
  '"': '"',
  '\\': '\\',
  '/': '/',
  b: '\b',
  f: '\f',
  n: '\n',
  r: '\r',
  t: '\t',
};

/** Read a JSON string starting after its opening quote. */
const readString = (text: string, start: number) => {
  let value = '';
  let i = start;
  while (i < text.length) {
    const char = text[i];
    if (char === '"') return { value, end: i + 1, complete: true };
    if (char === '\\') {
      const next = text[i + 1];
      if (next === undefined) break;
      if (next === 'u') {
        const hex = text.slice(i + 2, i + 6);
        if (hex.length < 4 || !/^[0-9a-fA-F]{4}$/.test(hex)) break;
        value += String.fromCharCode(parseInt(hex, 16));
        i += 6;
        continue;
      }
      value += ESCAPES[next] ?? next;
      i += 2;
      continue;
    }
    value += char;
    i += 1;
  }
  return { value, end: text.length, complete: false };
};

/** Skip a non-string value (number, literal, array, object); -1 if cut off. */
const skipValue = (text: string, start: number): number => {
  let depth = 0;
  let i = start;
  while (i < text.length) {
    const char = text[i];
    if (char === '"') {
      const string = readString(text, i + 1);
      if (!string.complete) return -1;
      i = string.end;
      continue;
    }
    if (char === '[' || char === '{') depth += 1;
    else if (char === ']' || char === '}') {
      if (depth === 0) return i;
      depth -= 1;
    } else if (char === ',' && depth === 0) return i;
    i += 1;
  }
  return -1;
};

const skipSpace = (text: string, start: number) => {
  let i = start;
  while (i < text.length && /\s/.test(text[i])) i += 1;
  return i;
};

/** Parse as many items of a JSON array as have arrived. */
const readPartialItems = (text: string, start: number): PartialItem[] => {
  const items: PartialItem[] = [];
  let i = start;
  for (;;) {
    i = skipSpace(text, i);
    if (text[i] === ',') i = skipSpace(text, i + 1);
    if (text[i] !== '{') return items;
    const item: PartialItem = {};
    items.push(item);
    i += 1;
    for (;;) {
      i = skipSpace(text, i);
      if (text[i] === ',') i = skipSpace(text, i + 1);
      if (text[i] === '}') {
        i += 1;
        break;
      }
      if (text[i] !== '"') return items;
      const key = readString(text, i + 1);
      if (!key.complete) return items;
      i = skipSpace(text, key.end);
      if (text[i] !== ':') return items;
      i = skipSpace(text, i + 1);
      if (i >= text.length) return items;
      if (text[i] === '"') {
        const value = readString(text, i + 1);
        item[key.value] = { value: value.value, complete: value.complete };
        if (!value.complete) return items;
        i = value.end;
      } else {
        const end = skipValue(text, i);
        if (end < 0) return items;
        i = end;
      }
    }
  }
};

/** An item's content: `content` when present, else the first alias the final parser takes. */
const contentOf = (item: PartialItem): PartialValue | undefined =>
  item.content ??
  CONTENT_ALIASES.map((key) => item[key]).find((value) => value !== undefined);

/**
 * Whether the text opens like a protocol reply: `[` then `{` or nothing yet,
 * optionally inside a ```json fence (or a fence still arriving).
 */
const PROTOCOL_START = /^\s*(?:`{1,3}(?:json)?\s*)?\[\s*(?:\{|$)/i;
/** A fence still arriving, before its `[`: show nothing rather than the raw text. */
const FENCE_ONLY = /^\s*`{1,3}(?:j(?:s(?:o(?:n)?)?)?)?\s*$/i;

/**
 * The visible reply of a structured reply still streaming: the `send`
 * contents so far, joined as the finished reply joins them. Null when the
 * text does not open like a protocol reply, so plain Markdown streams as is.
 * An empty string means it is a protocol reply with nothing to show yet.
 */
export const streamingStructuredReplyText = (text: string): string | null => {
  if (FENCE_ONLY.test(text) && text.trim().length > 0) return '';
  if (!PROTOCOL_START.test(text)) return null;
  const items = readPartialItems(text, text.indexOf('[') + 1);
  return items
    .filter((item) => item.type?.complete && item.type.value === 'send')
    .map((item) => contentOf(item)?.value ?? '')
    .filter((content) => content.trim().length > 0)
    .join('\n\n');
};

/**
 * The visible reply of a structured reply streaming as assistant activity
 * lines (split on newlines, trimmed). Read with the same rule as the word by
 * word stream (`liveStructuredReplyText`), so the two never show different
 * arrays: narration and complete examples before the reply are skipped.
 */
export const streamingStructuredReplyFromLines = (
  lines: readonly string[],
): string | null => liveStructuredReplyText(lines.join('\n'));

/**
 * Where the protocol array starts in streamed text: at the start, after a
 * newline, or else right after narration (`I'll check.[{"type"...`). A quoted
 * array inside a JSON string has escaped quotes (`[{\"`), so it never matches.
 */
const PROTOCOL_OPENING = /(?:^|\n)\s*(?:```(?:json)?\s*)?\[\s*(?:\{|$)|\[\s*\{\s*"/g;

/** Index just past the `]` that closes the array at `start`, or -1 while it is open. */
const arrayEnd = (text: string, start: number): number => {
  let depth = 0;
  let inString = false;
  let escaped = false;
  for (let i = start; i < text.length; i += 1) {
    const ch = text[i];
    if (inString) {
      if (escaped) escaped = false;
      else if (ch === '\\') escaped = true;
      else if (ch === '"') inString = false;
      continue;
    }
    if (ch === '"') inString = true;
    else if (ch === '[' || ch === '{') depth += 1;
    else if (ch === ']' || ch === '}') {
      depth -= 1;
      if (depth === 0) return i + 1;
    }
  }
  return -1;
};

/**
 * The send text so far of a streamed protocol reply; null if it is not one.
 * Narration may quote an example array before the reply, so a later array
 * that starts after a complete one wins over it, and a candidate that shows
 * nothing gives way to a later one. Arrays inside an open candidate belong
 * to it and are not tried. The backend's parse follows the same rule
 * (`last_separate_protocol_array`), so the kept reply is the one that streamed.
 */
export const liveStructuredReplyText = (text: string): string | null => {
  const start = liveReplyArrayStart(text);
  if (start === 'fence') return '';
  return start === null ? null : streamingStructuredReplyText(text.slice(start));
};

/**
 * Where the kept protocol array starts (see `liveStructuredReplyText`):
 * its index, 'fence' while only a json fence has arrived, null when the text
 * is not a protocol reply.
 */
const liveReplyArrayStart = (text: string): number | 'fence' | null => {
  let found: number | null = null;
  let best: number | null = null;
  let candidateEnd = 0;
  for (const match of text.matchAll(PROTOCOL_OPENING)) {
    const start = text.indexOf('[', match.index);
    if (start < candidateEnd) continue;
    const reply = streamingStructuredReplyText(text.slice(start));
    if (reply) best = start;
    if (found === null && reply !== null) found = start;
    const end = arrayEnd(text, start);
    if (end < 0) break;
    candidateEnd = end;
  }
  // Only the fence has arrived (a json fence, no `[` yet): a protocol reply
  // with nothing to show, not plain text to fall back to.
  if (found === null && FENCE_ONLY.test(text) && text.trim().length > 0) return 'fence';
  return best ?? found;
};

export interface LiveSend {
  /** The recipient, once its value has fully arrived. */
  to?: string;
  content: string;
  /** The content's closing quote has arrived. */
  complete: boolean;
}

/**
 * The `send` items so far of a streamed protocol reply, picked by the same
 * rule as `liveStructuredReplyText`; null if it is not one. Read-aloud uses
 * this to keep only what is sent to the user while the reply streams.
 */
export const liveStructuredSends = (text: string): LiveSend[] | null => {
  const start = liveReplyArrayStart(text);
  if (start === 'fence') return [];
  if (start === null) return null;
  return readPartialItems(text, start + 1)
    .filter((item) => item.type?.complete && item.type.value === 'send')
    .map((item) => {
      const content = contentOf(item);
      return {
        to: item.to?.complete ? item.to.value : undefined,
        content: content?.value ?? '',
        complete: content?.complete ?? false,
      };
    });
};
