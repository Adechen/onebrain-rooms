/**
 * The pronunciation dictionary: how terms are said when read aloud (written
 * form -> spoken form), plus spelling short all-capital acronyms letter by
 * letter. Applied to the text before it is cut into parts, for every engine.
 */

export interface PronunciationEntry {
  /** As written, matched exactly (case included) as a whole word. */
  term: string;
  /** What is said instead. */
  say: string;
}

export const MAX_LEXICON_ENTRIES = 200;
export const MAX_TERM_CHARS = 40;
export const MAX_SAY_CHARS = 80;

/** Starting entries; the user edits or removes them in Settings. */
export const DEFAULT_LEXICON: readonly PronunciationEntry[] = [
  { term: 'STM32', say: 'S T M 三十二' },
  { term: 'MOSFET', say: 'MOS FET' },
  { term: 'I²C', say: 'I square C' },
  { term: 'I2C', say: 'I square C' },
];

const clip = (value: string, max: number) => Array.from(value).slice(0, max).join('');

/** A saved dictionary, checked entry by entry; anything else gives the defaults. */
export const parseLexicon = (value: unknown): PronunciationEntry[] => {
  if (!Array.isArray(value)) return DEFAULT_LEXICON.map((entry) => ({ ...entry }));
  return value
    .filter(
      (entry): entry is PronunciationEntry =>
        Boolean(entry) &&
        typeof entry === 'object' &&
        typeof (entry as PronunciationEntry).term === 'string' &&
        typeof (entry as PronunciationEntry).say === 'string',
    )
    .slice(0, MAX_LEXICON_ENTRIES)
    .map((entry) => ({ term: clip(entry.term, MAX_TERM_CHARS), say: clip(entry.say, MAX_SAY_CHARS) }));
};

export interface PronunciationSettings {
  lexicon: readonly PronunciationEntry[];
  /** Say all-capital words of 2 to 5 letters (LDO, UART) letter by letter. */
  spellAcronyms: boolean;
}

const escapeRegExp = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

const ACRONYM = '[A-Z]{2,5}';

const plain = (text: string): PronouncedSegment[] => (text ? [{ written: text, spoken: text }] : []);

const isWordChar = (char: string | undefined) => char !== undefined && /[A-Za-z0-9]/.test(char);

/**
 * Where the words still being written begin: the last run of letters and
 * digits (`ST` may become `STM32`, `LD` may become `LDO`), or an earlier
 * word start whose rest may still become a term (`A` of `A B`).
 */
const pendingStart = (source: string, terms: readonly string[]): number => {
  let start = source.length;
  const run = /[A-Za-z0-9]+$/.exec(source);
  if (run) start = run.index;
  const longest = terms.reduce((max, term) => Math.max(max, term.length), 0);
  for (let i = Math.max(0, source.length - longest); i < start; i += 1) {
    if (isWordChar(source[i - 1])) continue;
    const rest = source.slice(i);
    if (terms.some((term) => term.startsWith(rest))) return i;
  }
  return start;
};

/** A stretch of text as written and as said (the same unless replaced). */
export interface PronouncedSegment {
  written: string;
  spoken: string;
}

export interface Pronounced {
  text: string;
  /** `text` piece by piece, each replaced word its own segment. */
  segments: PronouncedSegment[];
  /**
   * How much of `text` is settled: what comes after may still change as
   * more text arrives, so a streaming reply must not be cut inside it.
   */
  settled: number;
}

/**
 * `text` as it should be said. A term counts only as a whole word: not next
 * to a letter or digit, so `STM32` is not changed inside `STM32F4` (give
 * `STM32F4` its own entry). Longer terms win. Each word is replaced once and
 * what replaces it is never changed again. An entry with nothing to say is
 * one still being typed: it is skipped.
 *
 * While the text still streams (`final` false) the words at its end may be
 * cut off (`ST` of `STM32`): they are left as written and outside `settled`
 * until what follows them arrives.
 */
export const pronounce = (text: string, settings: PronunciationSettings, final: boolean): Pronounced => {
  const sayings = new Map<string, string>();
  for (const entry of settings.lexicon) {
    const term = entry.term.trim();
    const say = entry.say.trim();
    if (term && say && !sayings.has(term)) sayings.set(term, say);
  }
  const longest = [...sayings.keys()].sort((a, b) => b.length - a.length);
  const terms = longest.map(escapeRegExp);
  if (settings.spellAcronyms) terms.push(ACRONYM);
  if (terms.length === 0) return { text, segments: plain(text), settled: text.length };
  const pattern = new RegExp(`(?<![A-Za-z0-9])(?:${terms.join('|')})(?=[^A-Za-z0-9])`, 'g');
  // A space stands for "nothing follows" once the text is complete.
  const source = final ? `${text} ` : text;
  let pending = final ? source.length : pendingStart(source, longest);
  let said = '';
  let last = 0;
  const segments: PronouncedSegment[] = [];
  const keep = (written: string) => {
    if (written) segments.push({ written, spoken: written });
    return written;
  };
  for (const match of source.matchAll(pattern)) {
    const start = match.index ?? 0;
    const word = match[0];
    if (start >= pending) break;
    if (start + word.length > pending) {
      pending = start;
      break;
    }
    const spoken = sayings.get(word) ?? Array.from(word).join(' ');
    said += keep(source.slice(last, start)) + spoken;
    segments.push({ written: word, spoken });
    last = start + word.length;
  }
  if (final) return { text: said + keep(source.slice(last, -1)), segments, settled: Infinity };
  said += keep(source.slice(last, pending));
  return { text: said + keep(source.slice(pending)), segments, settled: said.length };
};

export const applyPronunciation = (text: string, settings: PronunciationSettings, final: boolean): string =>
  pronounce(text, settings, final).text;
