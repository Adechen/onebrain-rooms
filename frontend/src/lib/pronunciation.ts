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

/**
 * `text` as it should be said. A term counts only as a whole word: not next
 * to a letter or digit, so `STM32` is not changed inside `STM32F4` (give
 * `STM32F4` its own entry). Longer terms win. Each word is replaced once and
 * what replaces it is never changed again.
 *
 * A word at the very end of a text that is still streaming may be cut off
 * (`ST` of `STM32`), so it is left alone until something follows it; pass
 * `final` once the text is complete.
 */
export const applyPronunciation = (
  text: string,
  settings: PronunciationSettings,
  final: boolean,
): string => {
  const sayings = new Map<string, string>();
  for (const entry of settings.lexicon) {
    const term = entry.term.trim();
    if (term && !sayings.has(term)) sayings.set(term, entry.say.trim());
  }
  const longest = [...sayings.keys()].sort((a, b) => b.length - a.length);
  const terms = longest.map(escapeRegExp);
  if (settings.spellAcronyms) terms.push(ACRONYM);
  if (terms.length === 0) return text;
  const pattern = new RegExp(`(?<![A-Za-z0-9])(?:${terms.join('|')})(?=[^A-Za-z0-9])`, 'g');
  // A space stands for "nothing follows" once the text is complete.
  const source = final ? `${text} ` : text;
  const said = source.replace(pattern, (word: string, offset: number) => {
    if (!final) {
      // `A` followed by what may still grow into a longer term `A B`.
      const rest = source.slice(offset);
      if (longest.some((term) => term.length > word.length && term.startsWith(rest))) return word;
    }
    return sayings.get(word) ?? Array.from(word).join(' ');
  });
  return final ? said.slice(0, -1) : said;
};
