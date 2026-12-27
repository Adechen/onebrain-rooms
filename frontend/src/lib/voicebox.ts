/**
 * Voicebox, the local voice-cloning app, as a speech engine. Voicebox
 * refuses browser requests, so the server calls it (`/api/voicebox/*`).
 * Settings and playback live in `speech.ts`.
 */
import { handleApiResponse, makeRequest } from './apiCore';

export interface VoiceboxProfile {
  id: string;
  name: string;
  language: string | null;
}

export interface VoiceboxStatus {
  url: string;
  reachable: boolean;
  model_loaded: boolean;
  model_size: string | null;
  backend: string | null;
  profiles: VoiceboxProfile[];
  error: string | null;
}

export type VoiceboxLanguage = 'auto' | 'zh' | 'en' | 'ja' | 'ko';
export type VoiceboxModelSize = '0.6B' | '1.7B';

/** Same limit as the server (`MAX_SPEAK_CHARS`). */
export const MAX_SPEAK_CHARS = 5000;

const FILE_EXTENSION = /\.[A-Za-z][A-Za-z0-9]{0,7}$/;

/** A file path is read as its file name: `frontend/src/lib/speech.ts` → `speech.ts`. */
const shortenPaths = (text: string) =>
  text.replace(
    /(?<![\w.~/-])(~\/|\.{1,2}\/|\/)?((?:[\w.@-]+\/)+)([\w@-][\w.@-]*)/g,
    (path: string, root: string | undefined, _dirs: string, name: string) =>
      root || FILE_EXTENSION.test(name) ? name : path,
  );

/**
 * A web address is read as its site: `https://www.example.com/a?b` → `example.com`.
 * Only ASCII URL characters belong to it, so Chinese punctuation and words
 * right after it stay, and a trailing `.`, `,` and the like end the sentence.
 */
const shortenUrls = (text: string) =>
  text.replace(/\bhttps?:\/\/[\w\-.~:/?#@!$&'*+,;=%]+/g, (match) => {
    const [, url, tail] = /^(.*?)([.,;:!?']*)$/.exec(match) ?? [match, match, ''];
    try {
      return new URL(url).hostname.replace(/^www\./, '') + tail;
    } catch {
      return ` ${tail}`;
    }
  });

/**
 * What is worth hearing in a Markdown reply: code blocks, tables, commit
 * hashes and the `@member` a message opens with are dropped; links, web
 * addresses and file paths are reduced to their words, site or file name;
 * markup is removed. Then it is cut to the limit.
 *
 * A table row is any line that starts with `|`, so a row still streaming is
 * left out from its first character and the sentences before and after it
 * never shift.
 */
export const speakableText = (markdown: string, limit = MAX_SPEAK_CHARS): string => {
  const text = shortenPaths(
    shortenUrls(
      markdown
        .replace(/```[\s\S]*?(```|$)/g, ' ')
        .replace(/^[ \t]*\|.*$\n?/gm, '')
        .replace(/^[ \t]*:?-{3,}[-: \t]*\|[-|: \t]*$\n?/gm, '')
        .replace(/^[ \t]{0,3}([-*_])([ \t]*\1){2,}[ \t]*$/gm, '')
        .replace(/`([^`]*)`/g, '$1')
        .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
        .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1'),
    ),
  )
    .replace(/<[^>]+>/g, ' ')
    .replace(/\b(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{7,40}\b/g, ' ')
    .replace(/^\s{0,3}(#{1,6}|>|[-*+]|\d+[.)])\s+/gm, '')
    .replace(/^[ \t]*@[\w-]+[ \t]+/gm, '')
    .replace(/\|/g, ' ')
    .replace(/(\*\*|__|~~|\*|_)(\S[\s\S]*?\S|\S)\1/g, '$2')
    .replace(/[ \t]+/g, ' ')
    .split('\n')
    .map((line) => line.trim())
    .join('\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
  const chars = Array.from(text);
  return chars.length > limit ? chars.slice(0, limit).join('') : text;
};

/** The language to speak in: the chosen one, or guessed from the text. */
export const resolveVoiceboxLanguage = (
  text: string,
  setting: VoiceboxLanguage,
): Exclude<VoiceboxLanguage, 'auto'> => {
  if (setting !== 'auto') return setting;
  if (/[\p{Script=Hiragana}\p{Script=Katakana}]/u.test(text)) return 'ja';
  if (/\p{Script=Hangul}/u.test(text)) return 'ko';
  if (/\p{Script=Han}/u.test(text)) return 'zh';
  return 'en';
};

export const voiceboxApi = {
  status: async (): Promise<VoiceboxStatus> =>
    handleApiResponse<VoiceboxStatus>(await makeRequest('/api/voicebox/status')),
  /** WAV audio of `text` in the given voice. */
  speak: async (request: {
    text: string;
    profile_id: string;
    language: string;
    model_size: VoiceboxModelSize;
  }, signal?: AbortSignal): Promise<Blob> => {
    const response = await makeRequest('/api/voicebox/speak', {
      method: 'POST',
      body: JSON.stringify(request),
      signal,
    });
    if (!response.ok) {
      // Errors come back as the usual JSON envelope.
      await handleApiResponse<never>(response);
    }
    return response.blob();
  },
};
