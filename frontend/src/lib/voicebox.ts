/**
 * Read replies aloud with Voicebox, the local voice-cloning app. Voicebox
 * refuses browser requests, so the server calls it (`/api/voicebox/*`).
 * The settings live in this browser only: they choose a voice on this Mac.
 */
import { useCallback, useEffect, useRef, useState } from 'react';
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

export interface VoiceboxSettings {
  enabled: boolean;
  profileId: string;
  language: VoiceboxLanguage;
}

/** Same limit as the server (`MAX_SPEAK_CHARS`). */
export const MAX_SPEAK_CHARS = 5000;

export const VOICEBOX_SETTINGS_KEY = 'onebrain.voicebox';
const SETTINGS_EVENT = 'onebrain:voicebox-settings';
const LANGUAGES: readonly VoiceboxLanguage[] = ['auto', 'zh', 'en', 'ja', 'ko'];

export const DEFAULT_VOICEBOX_SETTINGS: VoiceboxSettings = {
  enabled: false,
  profileId: '',
  language: 'auto',
};

type SettingsStorage = Pick<Storage, 'getItem' | 'setItem'>;

const defaultStorage = (): SettingsStorage | null => {
  try {
    return typeof window === 'undefined' ? null : window.localStorage;
  } catch {
    return null;
  }
};

export const parseVoiceboxSettings = (raw: string | null): VoiceboxSettings => {
  if (!raw) return DEFAULT_VOICEBOX_SETTINGS;
  try {
    const value = JSON.parse(raw) as Partial<Record<keyof VoiceboxSettings, unknown>>;
    return {
      enabled: typeof value.enabled === 'boolean' ? value.enabled : false,
      profileId: typeof value.profileId === 'string' ? value.profileId : '',
      language: LANGUAGES.includes(value.language as VoiceboxLanguage)
        ? (value.language as VoiceboxLanguage)
        : 'auto',
    };
  } catch {
    return DEFAULT_VOICEBOX_SETTINGS;
  }
};

export const loadVoiceboxSettings = (
  storage: SettingsStorage | null = defaultStorage(),
): VoiceboxSettings => {
  try {
    return parseVoiceboxSettings(storage?.getItem(VOICEBOX_SETTINGS_KEY) ?? null);
  } catch {
    return DEFAULT_VOICEBOX_SETTINGS;
  }
};

export const saveVoiceboxSettings = (
  settings: VoiceboxSettings,
  storage: SettingsStorage | null = defaultStorage(),
): void => {
  storage?.setItem(VOICEBOX_SETTINGS_KEY, JSON.stringify(settings));
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new CustomEvent(SETTINGS_EVENT, { detail: settings }));
  }
};

/** The saved settings, kept current when the settings page changes them. */
export const useVoiceboxSettings = (): VoiceboxSettings => {
  const [settings, setSettings] = useState(loadVoiceboxSettings);
  useEffect(() => {
    const reload = () => setSettings(loadVoiceboxSettings());
    window.addEventListener(SETTINGS_EVENT, reload);
    window.addEventListener('storage', reload);
    return () => {
      window.removeEventListener(SETTINGS_EVENT, reload);
      window.removeEventListener('storage', reload);
    };
  }, []);
  return settings;
};

/**
 * What is worth hearing in a Markdown reply: code blocks, links, tables and
 * markup are dropped or reduced to their words, then cut to the limit.
 */
export const speakableText = (markdown: string, limit = MAX_SPEAK_CHARS): string => {
  const text = markdown
    .replace(/```[\s\S]*?(```|$)/g, ' ')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/<[^>]+>/g, ' ')
    .replace(/^\s{0,3}(#{1,6}|>|[-*+]|\d+[.)])\s+/gm, '')
    .replace(/^\s*\|?\s*:?-{3,}[-|:\s]*$\n?/gm, '')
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

export type ReadAloudFailure = 'no-voice' | 'failed';

/** The bits of an audio element the reader uses. */
export interface ReadAloudAudio {
  addEventListener: (type: 'ended', listener: () => void) => void;
  play: () => Promise<void>;
  pause: () => void;
}

/** Seams for tests; the app uses Voicebox and `new Audio`. */
export interface ReadAloudDeps {
  speak: typeof voiceboxApi.speak;
  createAudio: (blob: Blob) => { audio: ReadAloudAudio; release: () => void };
}

const browserAudio: ReadAloudDeps['createAudio'] = (blob) => {
  const url = URL.createObjectURL(blob);
  return { audio: new Audio(url), release: () => URL.revokeObjectURL(url) };
};

const DEFAULT_DEPS: ReadAloudDeps = { speak: voiceboxApi.speak, createAudio: browserAudio };

/**
 * One reply read aloud at a time. `toggle` starts reading a message, or stops
 * it when it is the one being read (or still being generated). Reading also
 * stops when `scope` changes (another chat is opened) or the feature is
 * switched off, so a reply never keeps talking with no button to stop it.
 */
export const useReadAloud = (
  onFailure: (reason: ReadAloudFailure, detail?: string) => void,
  options: { scope?: string | null; deps?: ReadAloudDeps } = {},
) => {
  const settings = useVoiceboxSettings();
  const deps = options.deps ?? DEFAULT_DEPS;
  const [activeId, setActiveId] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const current = useRef<{
    id: string;
    abort: AbortController;
    audio: ReadAloudAudio | null;
    release: (() => void) | null;
  } | null>(null);
  const failure = useRef(onFailure);
  failure.current = onFailure;

  const stop = useCallback(() => {
    const playing = current.current;
    current.current = null;
    if (playing) {
      playing.abort.abort();
      playing.audio?.pause();
      playing.release?.();
    }
    setActiveId(null);
    setLoading(false);
  }, []);

  useEffect(() => stop, [stop]);

  // Another chat opened: the reply being read belongs to the old one.
  useEffect(() => stop, [options.scope, stop]);

  // Switched off: the button is gone, so nothing may keep playing.
  useEffect(() => {
    if (!settings.enabled) stop();
  }, [settings.enabled, stop]);

  const toggle = useCallback(
    async (id: string, markdown: string) => {
      const same = current.current?.id === id;
      stop();
      if (same || !settings.enabled) return;
      if (!settings.profileId) {
        failure.current('no-voice');
        return;
      }
      const text = speakableText(markdown);
      if (!text) return;
      const entry = {
        id,
        abort: new AbortController(),
        audio: null as ReadAloudAudio | null,
        release: null as (() => void) | null,
      };
      current.current = entry;
      setActiveId(id);
      setLoading(true);
      try {
        const blob = await deps.speak(
          {
            text,
            profile_id: settings.profileId,
            language: resolveVoiceboxLanguage(text, settings.language),
          },
          entry.abort.signal,
        );
        if (current.current !== entry) return;
        const { audio, release } = deps.createAudio(blob);
        entry.audio = audio;
        entry.release = release;
        audio.addEventListener('ended', () => {
          if (current.current === entry) stop();
        });
        setLoading(false);
        await audio.play();
      } catch (error) {
        if (current.current !== entry) return;
        stop();
        failure.current('failed', error instanceof Error ? error.message : String(error));
      }
    },
    [settings.enabled, settings.profileId, settings.language, deps, stop],
  );

  return { enabled: settings.enabled, activeId, loading, toggle, stop };
};
