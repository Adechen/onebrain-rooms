/**
 * Reading replies aloud: settings, engines, sentence splitting, the playback
 * queue and the rule for which replies auto-read picks up. React glue lives
 * in `useSpeech.ts`; everything here is plain so it can be tested.
 *
 * The audio is always made on the server and played here, in the browser the
 * user is operating, so a phone on LAN access plays it itself and the host's
 * speaker stays silent.
 */
import { useEffect, useState } from 'react';
import { handleApiResponse, makeRequest } from './apiCore';
import { DEFAULT_LEXICON, parseLexicon, type PronunciationEntry } from './pronunciation';
import {
  resolveVoiceboxLanguage,
  voiceboxApi,
  type VoiceboxLanguage,
  type VoiceboxModelSize,
} from './voicebox';

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

export type SpeechEngine = 'macos' | 'voicebox-0.6B' | 'voicebox-1.7B';

export interface SpeechSettings {
  /** Silent: nothing is generated or played. On until the user turns it off. */
  muted: boolean;
  engine: SpeechEngine;
  macosVoice: string;
  /** Voicebox voice profile. */
  profileId: string;
  language: VoiceboxLanguage;
  /** A read-aloud button on each reply. */
  manual: boolean;
  /** New replies in the open chat are read as they arrive. */
  auto: boolean;
  /**
   * Back to muted each time the app opens, whatever was left on, so sound
   * turned on at home stays off at the office until asked for.
   */
  muteOnLaunch: boolean;
  /** Auto-read only what members send to the user, not their talk among themselves. */
  onlyToMe: boolean;
  /** Playback speed, 1 to 1.5. */
  rate: number;
  /** How terms are said: written form -> spoken form. */
  lexicon: PronunciationEntry[];
  /** Say short all-capital words (LDO, UART) letter by letter. */
  spellAcronyms: boolean;
}

export const SPEECH_ENGINES: readonly SpeechEngine[] = ['macos', 'voicebox-0.6B', 'voicebox-1.7B'];
export const DEFAULT_MACOS_VOICE = 'Meijia';
/** The System Settings voice (a Siri voice can only be used this way). */
export const SYSTEM_MACOS_VOICE = 'system';
export const SPEECH_SETTINGS_KEY = 'onebrain.speech';
/** Settings saved by the first, Voicebox-only version. */
export const LEGACY_VOICEBOX_SETTINGS_KEY = 'onebrain.voicebox';
const SETTINGS_EVENT = 'onebrain:speech-settings';
const LANGUAGES: readonly VoiceboxLanguage[] = ['auto', 'zh', 'en', 'ja', 'ko'];
export const SPEECH_RATES: readonly number[] = [1, 1.1, 1.2, 1.3, 1.4, 1.5];

export const DEFAULT_SPEECH_SETTINGS: SpeechSettings = {
  muted: true,
  engine: 'macos',
  macosVoice: DEFAULT_MACOS_VOICE,
  profileId: '',
  language: 'auto',
  manual: true,
  auto: false,
  muteOnLaunch: true,
  onlyToMe: true,
  rate: 1,
  lexicon: DEFAULT_LEXICON.map((entry) => ({ ...entry })),
  spellAcronyms: true,
};

const parseRate = (value: unknown): number => {
  if (typeof value !== 'number' || !Number.isFinite(value)) return DEFAULT_SPEECH_SETTINGS.rate;
  return Math.round(Math.min(1.5, Math.max(1, value)) * 10) / 10;
};

type SettingsStorage = Pick<Storage, 'getItem' | 'setItem'>;

const defaultStorage = (): SettingsStorage | null => {
  try {
    return typeof window === 'undefined' ? null : window.localStorage;
  } catch {
    return null;
  }
};

const asObject = (raw: string | null): Record<string, unknown> | null => {
  if (!raw) return null;
  try {
    const value: unknown = JSON.parse(raw);
    return value && typeof value === 'object' && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
};

export const parseSpeechSettings = (raw: string | null, legacyRaw: string | null = null): SpeechSettings => {
  const value = asObject(raw);
  if (!value) {
    // Keep the voice picked in the Voicebox-only version; stay muted.
    const legacy = asObject(legacyRaw);
    return {
      ...DEFAULT_SPEECH_SETTINGS,
      lexicon: parseLexicon(undefined),
      profileId: typeof legacy?.profileId === 'string' ? legacy.profileId : '',
      language: LANGUAGES.includes(legacy?.language as VoiceboxLanguage)
        ? (legacy?.language as VoiceboxLanguage)
        : 'auto',
    };
  }
  const bool = (key: keyof SpeechSettings) =>
    typeof value[key] === 'boolean' ? (value[key] as boolean) : (DEFAULT_SPEECH_SETTINGS[key] as boolean);
  return {
    muted: bool('muted'),
    engine: SPEECH_ENGINES.includes(value.engine as SpeechEngine)
      ? (value.engine as SpeechEngine)
      : DEFAULT_SPEECH_SETTINGS.engine,
    macosVoice:
      typeof value.macosVoice === 'string' && value.macosVoice.trim()
        ? value.macosVoice
        : DEFAULT_MACOS_VOICE,
    profileId: typeof value.profileId === 'string' ? value.profileId : '',
    language: LANGUAGES.includes(value.language as VoiceboxLanguage)
      ? (value.language as VoiceboxLanguage)
      : 'auto',
    manual: bool('manual'),
    auto: bool('auto'),
    muteOnLaunch: bool('muteOnLaunch'),
    onlyToMe: bool('onlyToMe'),
    rate: parseRate(value.rate),
    lexicon: parseLexicon(value.lexicon),
    spellAcronyms: bool('spellAcronyms'),
  };
};

export const loadSpeechSettings = (storage: SettingsStorage | null = defaultStorage()): SpeechSettings => {
  try {
    return parseSpeechSettings(
      storage?.getItem(SPEECH_SETTINGS_KEY) ?? null,
      storage?.getItem(LEGACY_VOICEBOX_SETTINGS_KEY) ?? null,
    );
  } catch {
    return DEFAULT_SPEECH_SETTINGS;
  }
};

/**
 * Where settings are kept besides this page's storage: the server, in
 * scopes. Most settings are shared; mute and the launch mute belong to the
 * device (the desktop app, or a browser on LAN access), so a phone that
 * turns sound on never makes the Mac start out loud at the office.
 */
export type SpeechSettingsScope = 'shared' | 'desktop' | 'lan';

export interface SpeechSettingsRemote {
  load: (scope: SpeechSettingsScope) => Promise<unknown>;
  save: (scope: SpeechSettingsScope, values: Record<string, unknown>) => Promise<unknown>;
}

export const speechSettingsApi: SpeechSettingsRemote = {
  load: async (scope) =>
    handleApiResponse<unknown>(await makeRequest(`/api/speech/settings/${scope}`)),
  save: async (scope, values) =>
    handleApiResponse<unknown>(
      await makeRequest(`/api/speech/settings/${scope}`, { method: 'PUT', body: JSON.stringify(values) }),
    ),
};

const DEVICE_FIELDS: readonly (keyof SpeechSettings)[] = ['muted', 'muteOnLaunch'];
const SHARED_FIELDS = (Object.keys(DEFAULT_SPEECH_SETTINGS) as (keyof SpeechSettings)[]).filter(
  (key) => !DEVICE_FIELDS.includes(key),
);

const pick = (value: unknown, keys: readonly (keyof SpeechSettings)[]): Record<string, unknown> => {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return {};
  const source = value as Record<string, unknown>;
  return Object.fromEntries(keys.filter((key) => key in source).map((key) => [key, source[key]]));
};

const isObject = (value: unknown) => Boolean(value) && typeof value === 'object' && !Array.isArray(value);

export const deviceScope = (): SpeechSettingsScope =>
  typeof window !== 'undefined' && '__TAURI__' in window ? 'desktop' : 'lan';

/**
 * Saves to one scope run one at a time, newest wins: a change made while a
 * save is in flight waits, and only the latest waiting values are sent, so
 * the server never ends up with an older value than the page.
 */
const saveQueues = new Map<SpeechSettingsScope, { pending: Record<string, unknown> | null; done: Promise<void> | null }>();

const queueSave = (server: SpeechSettingsRemote, scope: SpeechSettingsScope, values: Record<string, unknown>) => {
  let queue = saveQueues.get(scope);
  if (!queue) {
    queue = { pending: null, done: null };
    saveQueues.set(scope, queue);
  }
  queue.pending = values;
  if (queue.done) return;
  const run = queue;
  run.done = (async () => {
    while (run.pending) {
      const next = run.pending;
      run.pending = null;
      try {
        await server.save(scope, next);
      } catch {
        // Kept on this page; the next change saves again.
      }
    }
    run.done = null;
  })();
};

/** Tests: wait until every queued save has been sent. */
export const flushSpeechSettingsSaves = async () => {
  while ([...saveQueues.values()].some((queue) => queue.done)) {
    await Promise.all([...saveQueues.values()].map((queue) => queue.done));
  }
};

/** Set by `initSpeechSettings`: every change is also saved there. */
let remote: SpeechSettingsRemote | null = null;
/** Changes made while the saved settings are still loading. */
let changedWhileLoading: Partial<SpeechSettings> | null = null;

const saveScopes = (
  server: SpeechSettingsRemote,
  settings: SpeechSettings,
  which: { shared: boolean; device: boolean },
) => {
  if (which.shared) queueSave(server, 'shared', pick(settings, SHARED_FIELDS));
  if (which.device) queueSave(server, deviceScope(), pick(settings, DEVICE_FIELDS));
};

function persistChange(patch: Partial<SpeechSettings>, next: SpeechSettings) {
  if (changedWhileLoading) {
    Object.assign(changedWhileLoading, patch);
    return;
  }
  if (!remote) return;
  const keys = Object.keys(patch) as (keyof SpeechSettings)[];
  saveScopes(remote, next, {
    shared: keys.some((key) => SHARED_FIELDS.includes(key)),
    device: keys.some((key) => DEVICE_FIELDS.includes(key)),
  });
}

/** Save a change on top of what is saved (two quick changes keep both). */
export const updateSpeechSettings = (
  patch: Partial<SpeechSettings>,
  storage: SettingsStorage | null = defaultStorage(),
): SpeechSettings => {
  const next = { ...loadSpeechSettings(storage), ...patch };
  try {
    storage?.setItem(SPEECH_SETTINGS_KEY, JSON.stringify(next));
  } catch {
    // Storage full or blocked: the change still applies to this page.
  }
  persistChange(patch, next);
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new CustomEvent(SETTINGS_EVENT, { detail: next }));
  }
  return next;
};

/** Called once when the app opens: mute again unless the user opted out. */
export const applyLaunchMute = (storage: SettingsStorage | null = defaultStorage()) => {
  const settings = loadSpeechSettings(storage);
  if (settings.muteOnLaunch && !settings.muted) updateSpeechSettings({ muted: true }, storage);
};

/**
 * Called once when the app opens, after the launch mute. The desktop app's
 * server takes a new port on every launch, so this page's storage starts
 * empty each time; the settings saved on the server are loaded into it
 * (a scope with nothing saved yet gets the ones here). Changes made while
 * loading win over what was loaded and are saved. Then the launch mute
 * applies again, unless the user already set sound while loading.
 */
export const initSpeechSettings = async (
  server: SpeechSettingsRemote = speechSettingsApi,
  storage: SettingsStorage | null = defaultStorage(),
) => {
  const changed: Partial<SpeechSettings> = {};
  changedWhileLoading = changed;
  let shared: unknown;
  let device: unknown;
  let reachable = true;
  try {
    [shared, device] = await Promise.all([server.load('shared'), server.load(deviceScope())]);
  } catch {
    reachable = false;
  }
  changedWhileLoading = null;
  const merged = {
    ...loadSpeechSettings(storage),
    ...pick(shared, SHARED_FIELDS),
    ...pick(device, DEVICE_FIELDS),
    ...changed,
  };
  try {
    // Checked field by field whenever it is read.
    storage?.setItem(SPEECH_SETTINGS_KEY, JSON.stringify(merged));
  } catch {
    // Storage blocked: this page keeps its defaults.
  }
  remote = server;
  const settings = loadSpeechSettings(storage);
  const changedKeys = Object.keys(changed) as (keyof SpeechSettings)[];
  if (reachable) {
    saveScopes(server, settings, {
      shared: !isObject(shared) || changedKeys.some((key) => SHARED_FIELDS.includes(key)),
      device: !isObject(device) || changedKeys.some((key) => DEVICE_FIELDS.includes(key)),
    });
  }
  // Mutes (and saves that) unless opted out; tells open screens either way.
  if (!('muted' in changed) && settings.muteOnLaunch && !settings.muted) {
    updateSpeechSettings({ muted: true }, storage);
  } else if (typeof window !== 'undefined') {
    window.dispatchEvent(new CustomEvent(SETTINGS_EVENT, { detail: settings }));
  }
};

/** Tests only: stop saving to the server. */
export const resetSpeechSettingsRemote = () => {
  remote = null;
  changedWhileLoading = null;
};

/** The saved settings, kept current across components and tabs. */
export const useSpeechSettings = (): SpeechSettings => {
  const [settings, setSettings] = useState(loadSpeechSettings);
  useEffect(() => {
    const reload = () => setSettings(loadSpeechSettings());
    window.addEventListener(SETTINGS_EVENT, reload);
    window.addEventListener('storage', reload);
    return () => {
      window.removeEventListener(SETTINGS_EVENT, reload);
      window.removeEventListener('storage', reload);
    };
  }, []);
  return settings;
};

export const isVoiceboxEngine = (engine: SpeechEngine) => engine !== 'macos';

export const voiceboxModelSize = (engine: SpeechEngine): VoiceboxModelSize =>
  engine === 'voicebox-1.7B' ? '1.7B' : '0.6B';

/**
 * The shortest part Voicebox reads after the first sentence. Each request
 * costs over a second on top of generating at about real time (measured:
 * 1.6 s of audio in 2.9 s, 18 s in 18.3 s), so it gets a sentence or two at
 * a time, generated while the part before plays. Longer parts would make
 * the pause after the short first sentence longer.
 */
export const VOICEBOX_MIN_PART_CHARS = 40;

/** Whether a send's recipient is the user (`you`, or its aliases). */
export const isUserTarget = (to: string | undefined | null) =>
  typeof to === 'string' && ['you', 'user'].includes(to.trim().replace(/^@+/, '').toLowerCase());

// ---------------------------------------------------------------------------
// Engines
// ---------------------------------------------------------------------------

export interface MacVoice {
  name: string;
  locale: string;
}

export interface MacVoices {
  available: boolean;
  default_voice: string;
  voices: MacVoice[];
}

export const macosSpeechApi = {
  voices: async (): Promise<MacVoices> =>
    handleApiResponse<MacVoices>(await makeRequest('/api/speech/macos/voices')),
  speak: async (request: { text: string; voice: string }, signal?: AbortSignal): Promise<Blob> => {
    const response = await makeRequest('/api/speech/macos', {
      method: 'POST',
      body: JSON.stringify(request),
      signal,
    });
    if (!response.ok) await handleApiResponse<never>(response);
    return response.blob();
  },
};

export class SpeechError extends Error {
  constructor(
    public reason: 'no-voice' | 'failed',
    message: string,
  ) {
    super(message);
    this.name = 'SpeechError';
  }
}

/** WAV audio of `text` with the chosen engine. */
export const synthesizeSpeech = async (
  text: string,
  settings: SpeechSettings,
  signal: AbortSignal,
): Promise<Blob> => {
  if (!isVoiceboxEngine(settings.engine)) {
    return macosSpeechApi.speak({ text, voice: settings.macosVoice }, signal);
  }
  if (!settings.profileId) throw new SpeechError('no-voice', 'No Voicebox voice chosen');
  return voiceboxApi.speak(
    {
      text,
      profile_id: settings.profileId,
      language: resolveVoiceboxLanguage(text, settings.language),
      model_size: voiceboxModelSize(settings.engine),
    },
    signal,
  );
};

// ---------------------------------------------------------------------------
// Sentences
// ---------------------------------------------------------------------------

// A sentence ends at CJK or Latin end punctuation (with closing quotes or
// brackets), or a line break. A full stop counts only before a space, so
// "3.5" and "v1.2" stay whole.
const SENTENCE_END = /[。！？!?；;…]+["'」』）)\]]*|\.+["')\]]*(?=\s)|\n+/g;

/** The longest piece read in one request; longer sentences are cut. */
export const MAX_PART_CHARS = 200;

export const SOFT_BREAK = /[，,、：:\s]/;

/**
 * A sentence cut into pieces of at most `max` characters, preferably after a
 * comma or space in the second half of each piece. Each cut depends only on
 * the `max` characters before it, so a sentence that is still growing is
 * cut the same way later: every piece but the last is final.
 */
export const splitLongSentence = (sentence: string, max = MAX_PART_CHARS): string[] => {
  const chars = Array.from(sentence);
  const pieces: string[] = [];
  let start = 0;
  while (chars.length - start > max) {
    let cut = start + max;
    for (let i = start + max - 1; i >= start + Math.floor(max / 2); i -= 1) {
      if (SOFT_BREAK.test(chars[i])) {
        cut = i + 1;
        break;
      }
    }
    const piece = chars.slice(start, cut).join('').trim();
    if (piece) pieces.push(piece);
    start = cut;
  }
  const last = chars.slice(start).join('').trim();
  if (last) pieces.push(last);
  return pieces;
};

/**
 * The sentences of `text`, none longer than `MAX_PART_CHARS`. While a reply
 * still streams (`final` false) the unfinished last sentence is left out
 * (all but its last piece, when it is already long); it is picked up once
 * it ends.
 */
export const splitSentences = (text: string, final: boolean, max = MAX_PART_CHARS): string[] => {
  const sentences: string[] = [];
  let start = 0;
  for (const match of text.matchAll(SENTENCE_END)) {
    const end = (match.index ?? 0) + match[0].length;
    const sentence = text.slice(start, end).trim();
    if (sentence) sentences.push(...splitLongSentence(sentence, max));
    start = end;
  }
  const rest = splitLongSentence(text.slice(start).trim(), max);
  sentences.push(...(final ? rest : rest.slice(0, -1)));
  return sentences;
};

/** Sentences shorter than this are read together with the next ones. */
export const MIN_PART_CHARS = 16;

/**
 * Fewer, longer parts: after the first sentence (kept alone so reading starts
 * at once), short sentences are joined with the ones after until a part is
 * at least `min` characters. A part never changes once it is complete, so
 * the parts of a streaming reply only grow; while it streams (`final`
 * false) a short last group waits for more.
 */
export const mergeShortSentences = (
  sentences: readonly string[],
  final: boolean,
  min = MIN_PART_CHARS,
): string[] => groupShortSentences(sentences, final, min).map((group) => group.join(' '));

/** The sentences each part of `mergeShortSentences` is made of. */
export const groupShortSentences = (
  sentences: readonly string[],
  final: boolean,
  min = MIN_PART_CHARS,
): string[][] => groupShort(sentences, final, min, (sentence) => Array.from(sentence).length);

/** `groupShortSentences` for any items, `size` telling each one's length. */
export const groupShort = <T>(
  items: readonly T[],
  final: boolean,
  min: number,
  sizeOf: (item: T) => number,
): T[][] => {
  if (min <= 0 || items.length <= 1) return items.map((item) => [item]);
  const parts = [[items[0]]];
  let group: T[] = [];
  let size = 0;
  for (const item of items.slice(1)) {
    group.push(item);
    size += sizeOf(item);
    if (size >= min) {
      parts.push(group);
      group = [];
      size = 0;
    }
  }
  if (final && group.length > 0) parts.push(group);
  return parts;
};

// ---------------------------------------------------------------------------
// Playback queue
// ---------------------------------------------------------------------------

/** The bits of an audio element the player uses. */
export interface SpeechAudio {
  addEventListener: (type: 'ended' | 'error', listener: () => void) => void;
  play: () => Promise<void>;
  pause: () => void;
  playbackRate?: number;
}

export interface SpeechPlayerDeps {
  synthesize: (text: string, signal: AbortSignal) => Promise<Blob>;
  createAudio: (blob: Blob) => { audio: SpeechAudio; release: () => void };
  onError?: (error: unknown) => void;
  /** Playback speed, read for each part (and by `refreshRate`). */
  rate?: () => number;
}

export const browserAudio: SpeechPlayerDeps['createAudio'] = (blob) => {
  const url = URL.createObjectURL(blob);
  return { audio: new Audio(url), release: () => URL.revokeObjectURL(url) };
};

interface Track {
  key: string;
  parts: string[];
  next: number;
  final: boolean;
}

export interface SpeechPlayerState {
  /** The reply being read (or generated), if any. */
  activeKey: string | null;
  /** Its audio is still being generated. */
  loading: boolean;
}

const DONE_KEYS_KEPT = 500;

/**
 * Reads replies one after another, never two at once. Each reply is a track
 * of parts (sentences) that may still grow while it streams; the next track
 * starts only when the one before is complete and played. A reply is read
 * once: parts already queued are not queued again, and a finished or
 * cancelled reply is not picked up again (unless played on request).
 * `cancelAll` stops at once: playback, generation and the queue, and audio
 * that arrives afterwards is thrown away.
 */
export class SpeechPlayer {
  private tracks: Track[] = [];
  private done = new Set<string>();
  private generation = 0;
  private busy = false;
  private current: {
    abort: AbortController;
    audio: SpeechAudio | null;
    release: (() => void) | null;
    finish: (() => void) | null;
  } | null = null;
  /**
   * The next part, already being generated while the current one plays, so
   * there is no pause between sentences. Only one part ahead.
   */
  private prefetched: {
    track: Track;
    index: number;
    abort: AbortController;
    blob: Promise<Blob>;
  } | null = null;
  private state: SpeechPlayerState = { activeKey: null, loading: false };
  private listeners = new Set<() => void>();

  constructor(private deps: SpeechPlayerDeps) {}

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getState = (): SpeechPlayerState => this.state;

  private setState(next: SpeechPlayerState) {
    if (next.activeKey === this.state.activeKey && next.loading === this.state.loading) return;
    this.state = next;
    this.listeners.forEach((listener) => listener());
  }

  private markDone(key: string) {
    this.done.delete(key);
    this.done.add(key);
    while (this.done.size > DONE_KEYS_KEPT) {
      const oldest = this.done.values().next().value;
      if (oldest === undefined) break;
      this.done.delete(oldest);
    }
  }

  /**
   * All sentences of a reply known so far; only the ones not queued yet are
   * added. `final` says no more will come.
   */
  offer(key: string, parts: readonly string[], final: boolean) {
    if (this.done.has(key)) return;
    let track = this.tracks.find((candidate) => candidate.key === key);
    if (!track) {
      if (parts.length === 0 && !final) return;
      track = { key, parts: [], next: 0, final: false };
      this.tracks.push(track);
    }
    if (parts.length > track.parts.length) track.parts.push(...parts.slice(track.parts.length));
    track.final = track.final || final;
    if (this.busy) this.prefetchNext();
    void this.pump();
  }

  /** The part that plays after the current one, if it is known yet. */
  private nextPart(): { track: Track; index: number } | null {
    const [first, second] = this.tracks;
    if (!first) return null;
    if (first.next < first.parts.length) return { track: first, index: first.next };
    if (first.final && second && second.parts.length > 0) return { track: second, index: second.next };
    return null;
  }

  private dropPrefetch() {
    this.prefetched?.abort.abort();
    this.prefetched = null;
  }

  private prefetchNext() {
    if (this.prefetched) return;
    const next = this.nextPart();
    if (!next) return;
    const abort = new AbortController();
    const blob = this.deps.synthesize(next.track.parts[next.index], abort.signal);
    // A failure is handled when the part is played; never unhandled here.
    blob.catch(() => undefined);
    this.prefetched = { ...next, abort, blob };
  }

  /** The audio for a part: the prefetched one if it is this part. */
  private takeAudio(track: Track, index: number, signal: AbortSignal): { blob: Promise<Blob>; abort: AbortController | null } {
    const prefetched = this.prefetched;
    if (prefetched && prefetched.track === track && prefetched.index === index) {
      this.prefetched = null;
      return { blob: prefetched.blob, abort: prefetched.abort };
    }
    this.dropPrefetch();
    return { blob: this.deps.synthesize(track.parts[index], signal), abort: null };
  }

  /** The speed changed: apply it to what is playing now too. */
  refreshRate() {
    const audio = this.current?.audio;
    if (audio && this.deps.rate) audio.playbackRate = this.deps.rate();
  }

  /** Read one reply now, dropping whatever was playing or queued. */
  playNow(key: string, parts: readonly string[]) {
    this.cancelAll();
    this.done.delete(key);
    this.offer(key, parts, true);
  }

  /** Stop everything at once; nothing queued or in flight plays later. */
  cancelAll() {
    this.generation += 1;
    for (const track of this.tracks) this.markDone(track.key);
    this.tracks = [];
    this.dropPrefetch();
    const current = this.current;
    this.current = null;
    this.busy = false;
    if (current) {
      current.abort.abort();
      current.audio?.pause();
      current.release?.();
      current.finish?.();
    }
    this.setState({ activeKey: null, loading: false });
  }

  private async pump(): Promise<void> {
    if (this.busy) return;
    const track = this.tracks[0];
    if (!track) {
      this.setState({ activeKey: null, loading: false });
      return;
    }
    if (track.next >= track.parts.length) {
      if (track.final) {
        this.tracks.shift();
        this.markDone(track.key);
        return this.pump();
      }
      // Waiting for the reply to say more.
      this.setState({ activeKey: track.key, loading: true });
      return;
    }

    const generation = this.generation;
    const index = track.next;
    track.next += 1;
    this.busy = true;
    const current: NonNullable<SpeechPlayer['current']> = {
      abort: new AbortController(),
      audio: null,
      release: null,
      finish: null,
    };
    this.current = current;
    this.setState({ activeKey: track.key, loading: true });
    const source = this.takeAudio(track, index, current.abort.signal);
    if (source.abort) {
      // Cancelling the current part must also cancel its prefetched request.
      const prefetchAbort = source.abort;
      current.abort.signal.addEventListener('abort', () => prefetchAbort.abort());
    }
    try {
      const blob = await source.blob;
      if (generation !== this.generation) return;
      const { audio, release } = this.deps.createAudio(blob);
      if (this.deps.rate) audio.playbackRate = this.deps.rate();
      current.audio = audio;
      current.release = release;
      const ended = new Promise<void>((resolve) => {
        current.finish = resolve;
        audio.addEventListener('ended', () => resolve());
        audio.addEventListener('error', () => resolve());
      });
      this.setState({ activeKey: track.key, loading: false });
      await audio.play();
      // Generate the next part while this one plays.
      if (generation === this.generation) this.prefetchNext();
      await ended;
      if (generation !== this.generation) return;
      release();
    } catch (error) {
      if (generation !== this.generation) return;
      // Skip the rest of this reply rather than fail on every sentence.
      this.tracks = this.tracks.filter((candidate) => candidate !== track);
      if (this.prefetched?.track === track) this.dropPrefetch();
      this.markDone(track.key);
      this.deps.onError?.(error);
    }
    if (generation !== this.generation) return;
    this.current = null;
    this.busy = false;
    return this.pump();
  }
}

// ---------------------------------------------------------------------------
// Auto-read
// ---------------------------------------------------------------------------

export interface AutoReadMessage {
  /** The run id when there is one: a reply keeps it after it finishes. */
  key: string;
  running: boolean;
  text: string;
}

export interface AutoReadOffer {
  key: string;
  text: string;
  final: boolean;
}

/**
 * Which replies auto-read takes: only ones it saw still running while it
 * was on, in this chat. History, replies that were already running when it
 * was switched on (or unmuted, or the chat opened) and replies that came in
 * while muted are left alone.
 */
export class AutoReader {
  private skipped = new Set<string>();
  private followed = new Set<string>();
  private armed = false;

  /**
   * The user sent a new message: replies followed so far belong to the old
   * turn, even those that have not said a full sentence yet (a member still
   * thinking, or Voicebox waiting for the whole reply), so they are never
   * offered again. Replies that start after this are followed as usual.
   */
  newTurn() {
    for (const key of this.followed) this.skipped.add(key);
    this.followed.clear();
  }

  /** A new chat: forget everything. */
  reset() {
    this.skipped.clear();
    this.followed.clear();
    this.armed = false;
  }

  observe(messages: readonly AutoReadMessage[], active: boolean): AutoReadOffer[] {
    if (!active || !this.armed) {
      // Everything here now belongs to before reading was on, including a
      // reply that was being read when it went off.
      for (const message of messages) this.skipped.add(message.key);
      this.followed.clear();
      this.armed = active;
      return [];
    }
    const offers: AutoReadOffer[] = [];
    for (const message of messages) {
      if (this.skipped.has(message.key)) continue;
      if (message.running) this.followed.add(message.key);
      if (!this.followed.has(message.key)) {
        // Showed up already finished (loaded history): not new.
        this.skipped.add(message.key);
        continue;
      }
      offers.push({ key: message.key, text: message.text, final: !message.running });
      if (!message.running) {
        this.followed.delete(message.key);
        this.skipped.add(message.key);
      }
    }
    return offers;
  }
}
