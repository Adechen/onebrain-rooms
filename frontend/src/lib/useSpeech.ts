import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import {
  AutoReader,
  SpeechPlayer,
  browserAudio,
  splitSentences,
  streamsSentences,
  synthesizeSpeech,
  useSpeechSettings,
  type AutoReadMessage,
  type SpeechPlayerDeps,
  type SpeechSettings,
} from './speech';
import { speakableText } from './voicebox';
import {
  getLiveReplyText,
  liveStructuredReplyText,
  subscribeLiveReplies,
} from './liveReplyStore';

const EMPTY: readonly SpeechReply[] = [];

export type SpeechFailure = 'no-voice' | 'failed';

export interface SpeechReply {
  /** The run id when there is one: a reply keeps it after it finishes. */
  key: string;
  running: boolean;
  runId?: string;
  /** The finished reply's text (a running one reads its live text). */
  text: string;
}

/** Where the text of a running reply comes from, as it streams. */
export interface LiveReplySource {
  subscribe: (listener: () => void) => () => void;
  text: (runId: string) => string | null;
}

const liveReplies: LiveReplySource = {
  subscribe: subscribeLiveReplies,
  text: (runId) => liveStructuredReplyText(getLiveReplyText(runId)),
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
}

/** The parts a reply is read in: sentences for macOS, one piece otherwise. */
export const speechParts = (
  markdown: string,
  final: boolean,
  settings: Pick<SpeechSettings, 'engine'>,
): string[] => {
  const text = speakableText(markdown);
  if (streamsSentences(settings.engine)) return splitSentences(text, final);
  // Voicebox is too slow to go sentence by sentence; it reads a whole reply.
  return final && text ? [text] : [];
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
  useEffect(() => {
    player.cancelAll();
    reader.reset();
  }, [player, reader, scope]);
  useEffect(() => {
    player.cancelAll();
  }, [player, settings.engine, settings.macosVoice, settings.profileId]);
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
      const messages: AutoReadMessage[] = repliesRef.current.map((reply) => ({
        key: reply.key,
        running: reply.running,
        text: reply.running ? ((reply.runId && live.text(reply.runId)) || '') : reply.text,
      }));
      for (const offer of reader.observe(messages, autoOn)) {
        player.offer(
          offer.key,
          speechParts(offer.text, offer.final, settingsRef.current),
          offer.final,
        );
      }
    };
    observe();
    return autoOn ? live.subscribe(observe) : undefined;
  }, [player, reader, replies, live, autoOn, scope]);

  const toggle = useCallback(
    (key: string, markdown: string) => {
      if (player.getState().activeKey === key) {
        player.cancelAll();
        return;
      }
      const current = settingsRef.current;
      if (current.muted || !current.manual) return;
      const parts = speechParts(markdown, true, current);
      if (parts.length === 0) return;
      player.playNow(key, parts);
    },
    [player],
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
