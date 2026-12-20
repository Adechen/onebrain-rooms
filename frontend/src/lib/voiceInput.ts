/**
 * Speech to text with the browser's own recognition. The browser decides where
 * the audio goes: Safari may send it to Apple, Chrome sends it to Google.
 */

interface RecognitionResult {
  readonly length: number;
  [index: number]: { transcript: string };
}

interface Recognition {
  lang: string;
  continuous: boolean;
  interimResults: boolean;
  onresult: ((event: { results: ArrayLike<RecognitionResult> }) => void) | null;
  onerror: ((event: { error: string }) => void) | null;
  onend: (() => void) | null;
  start: () => void;
  stop: () => void;
  abort: () => void;
}

type RecognitionWindow = {
  isSecureContext?: boolean;
  __TAURI__?: unknown;
  navigator?: { userAgent?: string };
  SpeechRecognition?: new () => Recognition;
  webkitSpeechRecognition?: new () => Recognition;
};

export type VoiceInputEnd = 'done' | 'nothing-heard' | 'unavailable';

export interface VoiceInput {
  /** Stop listening; what was said is kept. */
  stop: () => void;
  /** Stop at once, with no further text or end report. */
  cancel: () => void;
}

const LANGUAGES: Record<string, string> = {
  'zh-tw': 'zh-TW',
  'zh-hant': 'zh-TW',
  zh: 'zh-CN',
  'zh-hans': 'zh-CN',
  ja: 'ja-JP',
  ko: 'ko-KR',
  fr: 'fr-FR',
  es: 'es-ES',
};

export const voiceLanguage = (lang: string): string => LANGUAGES[lang.toLowerCase()] ?? 'en-US';

/**
 * Start listening, or null when this page cannot: no recognition, no HTTPS, or
 * the Mac app, which has no microphone permission of its own.
 */
export const startVoiceInput = (
  options: { lang: string; onText: (text: string) => void; onEnd: (end: VoiceInputEnd) => void },
  view: RecognitionWindow = window as unknown as RecognitionWindow,
): VoiceInput | null => {
  const Recognizer = view.SpeechRecognition ?? view.webkitSpeechRecognition;
  if (!Recognizer || view.isSecureContext === false || view.__TAURI__) return null;
  const recognition = new Recognizer();
  recognition.lang = voiceLanguage(options.lang);
  // Chrome on Android repeats earlier words when it keeps listening.
  recognition.continuous = !/Android/i.test(view.navigator?.userAgent ?? '');
  recognition.interimResults = true;

  let finished = false;
  let heard = false;
  const finish = (end: VoiceInputEnd) => {
    if (finished) return;
    finished = true;
    options.onEnd(end);
  };
  recognition.onresult = (event) => {
    if (finished) return;
    const text = Array.from(event.results, (result) => result[0]?.transcript ?? '').join('');
    if (!text.trim()) return;
    heard = true;
    options.onText(text);
  };
  recognition.onerror = ({ error }) => {
    if (error === 'no-speech') finish(heard ? 'done' : 'nothing-heard');
    else if (error !== 'aborted') finish(heard ? 'done' : 'unavailable');
  };
  recognition.onend = () => finish(heard ? 'done' : 'nothing-heard');
  try {
    recognition.start();
  } catch {
    return null;
  }
  return {
    stop: () => recognition.stop(),
    cancel: () => {
      finished = true;
      recognition.abort();
    },
  };
};

const NO_SPACE = /[\s\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{P}]/u;

/** Put `spoken` between the texts around the cursor. */
export const insertSpokenText = (before: string, spoken: string, after: string): string => {
  const text = spoken.trim();
  const gap = (left: string, right: string) => {
    const a = Array.from(left).at(-1);
    const b = Array.from(right)[0];
    return a && b && !NO_SPACE.test(a) && !NO_SPACE.test(b) ? ' ' : '';
  };
  return `${before}${gap(before, text)}${text}${gap(text, after)}${after}`;
};
