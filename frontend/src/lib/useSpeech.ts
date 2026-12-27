import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import {
  AutoReader,
  MIN_PART_CHARS,
  SpeechPlayer,
  browserAudio,
  isUserTarget,
  mergeShortSentences,
  splitSentences,
  VOICEBOX_MIN_PART_CHARS,
  isVoiceboxEngine,
  synthesizeSpeech,
  useSpeechSettings,
  type AutoReadMessage,
  type SpeechPlayerDeps,
  type SpeechSettings,
} from './speech';
import { speakableText } from './voicebox';
import { pronounce, type PronunciationSettings } from './pronunciation';
import {
  getLiveReplyText,
  liveStructuredReplyText,
  liveStructuredSends,
  subscribeLiveReplies,
} from './liveReplyStore';
import type { LiveSend } from './streamingReply';

const EMPTY: readonly SpeechReply[] = [];

export type SpeechFailure = 'no-voice' | 'failed';

export interface SpeechReply {
  /** The run id when there is one: a reply keeps it after it finishes. */
  key: string;
  running: boolean;
  runId?: string;
  /** The finished reply's text (a running one reads its live text). */
  text: string;
  /**
   * Who a finished protocol send went to. A run that sends to several
   * members leaves one message per send, all with the run's key.
   */
  to?: string;
}

/** Where the text of a running reply comes from, as it streams. */
export interface LiveReplySource {
  subscribe: (listener: () => void) => () => void;
  /** With `onlyToMe`, only the sends addressed to the user. */
  text: (runId: string, onlyToMe: boolean) => string | null;
}

/**
 * The streaming text of the sends to the user. A send counts once its
 * recipient has arrived, so nothing meant for another member is read first
 * and dropped later. When the last one is complete its final sentence is
 * closed, so it is read without waiting for the run to end.
 */
export const textSentToUser = (sends: readonly LiveSend[]): string => {
  const mine = sends.filter((send) => isUserTarget(send.to));
  const text = mine.map((send) => send.content).join('\n\n');
  return mine.length > 0 && mine[mine.length - 1].complete ? `${text}\n` : text;
};

const liveReplies: LiveReplySource = {
  subscribe: subscribeLiveReplies,
  text: (runId, onlyToMe) => {
    const raw = getLiveReplyText(runId);
    if (!onlyToMe) return liveStructuredReplyText(raw);
    const sends = liveStructuredSends(raw);
    return sends === null ? null : textSentToUser(sends);
  },
};

export interface UseSpeechOptions {
  /** The open chat: switching it stops reading and starts auto-read afresh. */
  scope?: string | null;
  /**
   * The user's latest message in the chat. A new one starts a new turn:
   * whatever is still being read or queued from before is dropped, so the
   * answers to the new message are heard next instead of after the old ones.
   */
  turnKey?: string | null;
  /** Replies of the open chat, oldest first. */
  replies?: readonly SpeechReply[];
  live?: LiveReplySource;
  onFailure?: (reason: SpeechFailure, detail?: string) => void;
  /** Seams for tests. */
  deps?: Pick<SpeechPlayerDeps, 'synthesize' | 'createAudio'>;
  /** See `mergeShortSentences`; tests pass 0 to read sentence by sentence. */
  minPartChars?: number;
}

/**
 * The parts a reply is read in, as it streams: the first sentence alone, so
 * reading starts at once, then sentences joined into parts of at least
 * `minPartChars` (macOS) or `VOICEBOX_MIN_PART_CHARS` (Voicebox, slower per
 * request).
 */
export const speechParts = (
  markdown: string,
  final: boolean,
  settings: Pick<SpeechSettings, 'engine'> & Partial<PronunciationSettings>,
  minPartChars = MIN_PART_CHARS,
): string[] => {
  // A line break ends a sentence, also the last one (cleaning trims it).
  const closed = final || /\n[ \t]*$/.test(markdown);
  // Never cut the whole text: each part is short enough for one request.
  const said = pronounce(
    speakableText(markdown, Infinity),
    { lexicon: settings.lexicon ?? [], spellAcronyms: settings.spellAcronyms ?? false },
    closed,
  );
  // Words still being written may yet be said differently: a long sentence
  // is never cut inside them, so a part once read never changes.
  const text = closed ? said.text : said.text.slice(0, said.settled);
  const min = isVoiceboxEngine(settings.engine) ? VOICEBOX_MIN_PART_CHARS : minPartChars;
  return mergeShortSentences(splitSentences(text, closed), final, min);
};

/**
 * One entry per run, as auto-read sees it. A finished run may have left
 * several messages (one per send) that arrive one at a time; their text is
 * what the run streamed when that is longer, since the first message alone
 * can replace the running card before the send to the user is saved. With
 * `onlyToMe`, sends to other members are left out.
 */
const runMessages = (
  replies: readonly SpeechReply[],
  onlyToMe: boolean,
  live: LiveReplySource,
  lastLive: Map<string, string>,
): AutoReadMessage[] => {
  const runs = new Map<string, { running: boolean; runId?: string; texts: string[] }>();
  for (const reply of replies) {
    let run = runs.get(reply.key);
    if (!run) {
      run = { running: false, texts: [] };
      runs.set(reply.key, run);
    }
    run.running ||= reply.running;
    run.runId ??= reply.runId;
    if (reply.running) continue;
    if (onlyToMe && reply.to !== undefined && !isUserTarget(reply.to)) continue;
    run.texts.push(reply.text);
  }
  return [...runs].map(([key, run]) => {
    if (run.running) {
      const text = (run.runId && live.text(run.runId, onlyToMe)) || '';
      if (text) lastLive.set(key, text);
      return { key, running: true, text };
    }
    const saved = run.texts.join('\n\n');
    const streamed = lastLive.get(key);
    if (!streamed) return { key, running: false, text: saved };
    const longer =
      Array.from(speakableText(streamed, Infinity)).length >
      Array.from(speakableText(saved, Infinity)).length
        ? streamed
        : saved;
    return { key, running: false, text: longer };
  });
};

/**
 * Read-aloud for the chat screen: the button on each reply and auto-read.
 * Muting stops everything at once and nothing is generated while muted.
 */
export const useSpeech = ({
  scope = null,
  turnKey = null,
  replies = EMPTY,
  live = liveReplies,
  onFailure,
  deps,
  minPartChars = MIN_PART_CHARS,
}: UseSpeechOptions = {}) => {
  const settings = useSpeechSettings();
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const failureRef = useRef(onFailure);
  failureRef.current = onFailure;

  const player = useMemo(
    () =>
      new SpeechPlayer({
        synthesize:
          deps?.synthesize ??
          ((text, signal) => synthesizeSpeech(text, settingsRef.current, signal)),
        createAudio: deps?.createAudio ?? browserAudio,
        rate: () => settingsRef.current.rate,
        onError: (error) => {
          const reason =
            error && typeof error === 'object' && 'reason' in error && error.reason === 'no-voice'
              ? 'no-voice'
              : 'failed';
          failureRef.current?.(reason, error instanceof Error ? error.message : String(error));
        },
      }),
    // A player for the life of the screen; deps only change in tests.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );
  const reader = useRef(new AutoReader()).current;
  const state = useSyncExternalStore(player.subscribe, player.getState, player.getState);

  const audible = !settings.muted;
  const autoOn = audible && settings.auto;
  const manualOn = audible && settings.manual;

  // Unmount, muting, another chat, another engine or voice: stop at once.
  useEffect(() => () => player.cancelAll(), [player]);
  // What each followed run last streamed, kept for when it finishes (see below).
  const lastLive = useRef(new Map<string, string>()).current;
  useEffect(() => {
    player.cancelAll();
    reader.reset();
    lastLive.clear();
  }, [player, reader, lastLive, scope]);
  // A different filter or dictionary would change the text of a reply mid-way.
  // (Compared as text: every settings load gives a new dictionary array.)
  const pronunciation = JSON.stringify([settings.lexicon, settings.spellAcronyms]);
  useEffect(() => {
    player.cancelAll();
  }, [player, settings.engine, settings.macosVoice, settings.profileId, settings.onlyToMe, pronunciation]);
  // What was streamed under the other filter must not stand in for a
  // finished reply (it may hold sends to other members).
  useEffect(() => {
    lastLive.clear();
  }, [lastLive, settings.onlyToMe]);
  useEffect(() => {
    player.refreshRate();
  }, [player, settings.rate]);
  // Muted makes both false, so muting always lands here.
  useEffect(() => {
    if (!autoOn && !manualOn) player.cancelAll();
  }, [player, autoOn, manualOn]);

  // The user spoke again: drop the old turn before the new replies are
  // offered (this effect runs before the one below in the same commit).
  const turnRef = useRef(turnKey);
  useEffect(() => {
    if (turnRef.current === turnKey) return;
    turnRef.current = turnKey;
    reader.newTurn();
    player.cancelAll();
  }, [player, reader, turnKey]);

  // Auto-read: offer the new replies' sentences as they grow. Live text
  // streams outside React, so it is followed here without re-rendering the
  // chat on every word. Also runs when auto-read turns on, so what is
  // already here counts as old.
  const repliesRef = useRef(replies);
  repliesRef.current = replies;
  useEffect(() => {
    const observe = () => {
      const current = settingsRef.current;
      const messages = runMessages(repliesRef.current, current.onlyToMe, live, lastLive);
      for (const offer of reader.observe(messages, autoOn)) {
        if (offer.final) lastLive.delete(offer.key);
        player.offer(
          offer.key,
          speechParts(offer.text, offer.final, current, minPartChars),
          offer.final,
        );
      }
    };
    observe();
    return autoOn ? live.subscribe(observe) : undefined;
  }, [player, reader, replies, live, lastLive, autoOn, scope, minPartChars]);

  const toggle = useCallback(
    (key: string, markdown: string) => {
      if (player.getState().activeKey === key) {
        player.cancelAll();
        return;
      }
      const current = settingsRef.current;
      if (current.muted || !current.manual) return;
      const parts = speechParts(markdown, true, current, minPartChars);
      if (parts.length === 0) return;
      player.playNow(key, parts);
    },
    [player, minPartChars],
  );

  return {
    settings,
    /** Show the read-aloud button on replies. */
    manualEnabled: manualOn,
    activeKey: state.activeKey,
    loading: state.loading,
    toggle,
    stop: useCallback(() => player.cancelAll(), [player]),
  };
};

/**
 * The settings page's test button. It obeys mute like everything else: it
 * does nothing while muted, and muting (or changing engine or voice) stops
 * a test that is generating or playing at once; late audio is dropped.
 */
export const useSpeechTest = (deps?: Pick<SpeechPlayerDeps, 'synthesize' | 'createAudio'>) => {
  const settings = useSpeechSettings();
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const [testing, setTesting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const current = useRef<{ abort: AbortController; stop: () => void } | null>(null);

  const stop = useCallback(() => {
    const entry = current.current;
    current.current = null;
    if (entry) {
      entry.abort.abort();
      entry.stop();
    }
    setTesting(false);
  }, []);

  useEffect(() => stop, [stop]);
  useEffect(() => {
    stop();
  }, [stop, settings.muted, settings.engine, settings.macosVoice, settings.profileId]);

  const start = useCallback(
    async (text: string) => {
      stop();
      if (settingsRef.current.muted) return;
      const abort = new AbortController();
      const entry = { abort, stop: () => undefined as void };
      current.current = entry;
      setTesting(true);
      setError(null);
      try {
        const blob = await (deps?.synthesize ??
          ((t: string, signal: AbortSignal) => synthesizeSpeech(t, settingsRef.current, signal)))(
          text,
          abort.signal,
        );
        if (current.current !== entry) return;
        const { audio, release } = (deps?.createAudio ?? browserAudio)(blob);
        audio.playbackRate = settingsRef.current.rate;
        entry.stop = () => {
          audio.pause();
          release();
        };
        audio.addEventListener('ended', () => {
          if (current.current === entry) stop();
        });
        await audio.play();
      } catch (err) {
        if (current.current !== entry) return;
        setError(err instanceof Error ? err.message : String(err));
        stop();
      }
    },
    [deps, stop],
  );

  return { muted: settings.muted, testing, error, start, stop };
};
