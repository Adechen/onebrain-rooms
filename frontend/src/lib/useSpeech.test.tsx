// Run with: pnpm exec tsx src/lib/useSpeech.test.tsx
// Nothing here plays sound: audio is a fake and synthesis is injected.
import assert from 'node:assert/strict';
import { JSDOM } from 'jsdom';
import React, { act } from 'react';
import { createRoot } from 'react-dom/client';

const dom = new JSDOM('<!doctype html><div id="root"></div>', { url: 'http://localhost' });
Object.assign(globalThis, {
  window: dom.window,
  document: dom.window.document,
  HTMLElement: dom.window.HTMLElement,
  Event: dom.window.Event,
  CustomEvent: dom.window.CustomEvent,
  IS_REACT_ACT_ENVIRONMENT: true,
});

const { updateSpeechSettings, SPEECH_SETTINGS_KEY } = await import('./speech');
const { useSpeech, useSpeechTest } = await import('./useSpeech');
type Reply = import('./useSpeech').SpeechReply;
type Live = import('./useSpeech').LiveReplySource;
type Deps = NonNullable<import('./useSpeech').UseSpeechOptions['deps']>;

class FakeAudio {
  playing = false;
  private listeners: Array<() => void> = [];
  addEventListener(_type: string, listener: () => void) {
    this.listeners.push(listener);
  }
  play = async () => {
    this.playing = true;
  };
  pause = () => {
    this.playing = false;
  };
  end() {
    this.playing = false;
    this.listeners.forEach((listener) => listener());
  }
}

let fakesSeq = 0;
const makeFakes = () => {
  const id = ++fakesSeq;
  const requests: Array<{ text: string; signal: AbortSignal; resolve: () => void }> = [];
  const audios: FakeAudio[] = [];
  const deps: Deps = {
    synthesize: (text, signal) =>
      new Promise<Blob>((resolve) => {
        requests.push({ text, signal, resolve: () => resolve(new Blob([text])) });
      }),
    createAudio: () => {
      const audio = new FakeAudio();
      audios.push(audio);
      return { audio, release: () => undefined };
    },
  };
  const texts = new Map<string, string>();
  const listeners = new Set<() => void>();
  const live: Live = {
    subscribe: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    text: (runId) => texts.get(runId) ?? null,
  };
  const stream = (runId: string, text: string) =>
    act(async () => {
      texts.set(runId, text);
      listeners.forEach((listener) => listener());
    });
  return { id, deps, live, requests, audios, stream, playing: () => audios.filter((a) => a.playing) };
};

type Speech = ReturnType<typeof useSpeech>;
let speech: Speech | null = null;
function Harness(props: { scope: string; replies: Reply[]; fakes: ReturnType<typeof makeFakes>; turn?: string }) {
  speech = useSpeech({
    scope: props.scope,
    turnKey: props.turn ?? null,
    replies: props.replies,
    live: props.fakes.live,
    deps: props.fakes.deps,
  });
  return null;
}

const root = createRoot(document.getElementById('root')!);
const render = (scope: string, replies: Reply[], fakes: ReturnType<typeof makeFakes>, turn?: string) =>
  // A fresh hook per scenario (the player keeps the deps it was made with).
  act(async () => root.render(<Harness key={fakes.id} scope={scope} replies={replies} fakes={fakes} turn={turn} />));
const settle = () =>
  act(async () => {
    for (let i = 0; i < 6; i += 1) await Promise.resolve();
  });
const set = (patch: Parameters<typeof updateSpeechSettings>[0]) => act(async () => void updateSpeechSettings(patch));
const finishRequest = async (fakes: ReturnType<typeof makeFakes>, index: number) => {
  await act(async () => fakes.requests[index].resolve());
  await settle();
};

window.localStorage.removeItem(SPEECH_SETTINGS_KEY);
const history: Reply[] = [{ key: 'old', running: false, text: '以前的回覆。' }];

// 1. Muted by default: no button, no generation, even with auto-read on.
{
  const fakes = makeFakes();
  await set({ auto: true });
  await render('chat-1', history, fakes);
  assert.equal(speech!.settings.muted, true);
  assert.equal(speech!.manualEnabled, false);
  await act(async () => speech!.toggle('old', '以前的回覆。'));
  const running = [...history, { key: 'run-1', running: true, runId: 'run-1', text: '' }];
  await render('chat-1', running, fakes);
  await fakes.stream('run-1', '第一句。第二句。');
  await settle();
  assert.equal(fakes.requests.length, 0, 'nothing generated while muted');
}

// 2. Unmuted with auto-read: a new reply is read sentence by sentence as it
//    streams; muting stops it at once and its late audio never plays;
//    unmuting does not read what came in meanwhile.
{
  const fakes = makeFakes();
  await render('chat-2', history, fakes);
  await set({ muted: false, auto: true, engine: 'macos' });
  assert.equal(speech!.manualEnabled, true);
  const running = [...history, { key: 'run-2', running: true, runId: 'run-2', text: '' }];
  await render('chat-2', running, fakes);
  await fakes.stream('run-2', '你好。這是');
  await settle();
  assert.deepEqual(fakes.requests.map((r) => r.text), ['你好。']);
  await fakes.stream('run-2', '你好。這是第二句。');
  await fakes.stream('run-2', '你好。這是第二句。'); // same text again: no duplicate
  await finishRequest(fakes, 0);
  assert.equal(fakes.playing().length, 1);
  await act(async () => fakes.audios[0].end());
  await settle();
  assert.deepEqual(fakes.requests.map((r) => r.text), ['你好。', '這是第二句。']);

  // Mute while the second sentence is generating.
  await set({ muted: true });
  assert.equal(fakes.requests[1].signal.aborted, true);
  assert.equal(speech!.activeKey, null);
  await finishRequest(fakes, 1);
  assert.equal(fakes.audios.length, 1, 'late audio after muting is dropped');

  // More text and the end arrive while muted; then unmute.
  await fakes.stream('run-2', '你好。這是第二句。第三句。');
  const finished = [...history, { key: 'run-2', running: false, runId: 'run-2', text: '你好。這是第二句。第三句。' }];
  await render('chat-2', finished, fakes);
  await set({ muted: false });
  await settle();
  assert.equal(fakes.requests.length, 2, 'the backlog is not read after unmuting');

  // A reply that starts after unmuting is read.
  const next = [...finished, { key: 'run-3', running: true, runId: 'run-3', text: '' }];
  await render('chat-2', next, fakes);
  await fakes.stream('run-3', '新的一則。');
  await settle();
  assert.equal(fakes.requests.at(-1)!.text, '新的一則。');

  // Mute while playing: stops at once.
  await finishRequest(fakes, 2);
  assert.equal(fakes.playing().length, 1);
  await set({ muted: true });
  assert.equal(fakes.playing().length, 0);
}

// 3. Switching chats while generating: aborted, never plays, and the new
//    chat's history is not read.
{
  const fakes = makeFakes();
  await set({ muted: false, auto: true });
  await render('chat-3', history, fakes);
  const running = [...history, { key: 'run-4', running: true, runId: 'run-4', text: '' }];
  await render('chat-3', running, fakes);
  await fakes.stream('run-4', '切換前。');
  await settle();
  assert.equal(fakes.requests.length, 1);
  await render('chat-4', [], fakes);
  assert.equal(fakes.requests[0].signal.aborted, true);
  await finishRequest(fakes, 0);
  assert.equal(fakes.audios.length, 0);
  const otherHistory: Reply[] = [{ key: 'h', running: false, text: '別的對話歷史。' }];
  await render('chat-4', otherHistory, fakes);
  await settle();
  assert.equal(fakes.requests.length, 1, 'history of the new chat is not read');

  // A chat opened while one of its replies is already running: not read.
  const busy: Reply[] = [{ key: 'run-x', running: true, runId: 'run-x', text: '' }];
  await render('chat-5b', busy, fakes);
  await fakes.stream('run-x', '開啟前就在跑。');
  await settle();
  assert.equal(fakes.requests.length, 1, 'a reply running before the switch is not read');
}

// 4. Voicebox waits for the whole reply; changing the model stops reading.
{
  const fakes = makeFakes();
  await set({ muted: false, auto: true, engine: 'voicebox-0.6B', profileId: 'p1' });
  await render('chat-5', history, fakes);
  const running = [...history, { key: 'run-5', running: true, runId: 'run-5', text: '' }];
  await render('chat-5', running, fakes);
  await fakes.stream('run-5', '第一句。第二句。');
  await settle();
  assert.equal(fakes.requests.length, 0, 'Voicebox does not go sentence by sentence');
  const finished = [...history, { key: 'run-5', running: false, runId: 'run-5', text: '第一句。第二句。' }];
  await render('chat-5', finished, fakes);
  await settle();
  assert.deepEqual(fakes.requests.map((r) => r.text), ['第一句。第二句。']);
  await set({ engine: 'voicebox-1.7B' });
  assert.equal(fakes.requests[0].signal.aborted, true, 'model change stops reading');
  await set({ engine: 'macos' });
}

// 5. Manual button: click reads, second click stops; auto-read off by itself.
{
  const fakes = makeFakes();
  await set({ muted: false, auto: false, manual: true });
  await render('chat-6', history, fakes);
  const running = [...history, { key: 'run-6', running: true, runId: 'run-6', text: '' }];
  await render('chat-6', running, fakes);
  await fakes.stream('run-6', '不該自動念。');
  await settle();
  assert.equal(fakes.requests.length, 0, 'auto-read is off');
  await act(async () => speech!.toggle('old', '以前的回覆。第二句。'));
  await settle();
  assert.equal(speech!.activeKey, 'old');
  assert.equal(fakes.requests[0].text, '以前的回覆。');
  await act(async () => speech!.toggle('old', '以前的回覆。第二句。'));
  assert.equal(speech!.activeKey, null);
  assert.equal(fakes.requests[0].signal.aborted, true);
  // Manual off hides the button and does nothing.
  await set({ manual: false });
  assert.equal(speech!.manualEnabled, false);
  await act(async () => speech!.toggle('old', '以前的回覆。'));
  assert.equal(fakes.requests.length, 1);
}

// 7. The user speaks again: the old reply stops and the new answer is next.
{
  const fakes = makeFakes();
  await set({ muted: false, auto: true, manual: true, engine: 'macos' });
  await render('chat-7', history, fakes, 'u1');
  // Two members answer the first message; the first is being read.
  const first = [
    ...history,
    { key: 'a1', running: true, runId: 'a1', text: '' },
    { key: 'b1', running: true, runId: 'b1', text: '' },
  ];
  await render('chat-7', first, fakes, 'u1');
  await fakes.stream('a1', '舊回覆第一句。舊回覆第二句。');
  await fakes.stream('b1', '另一位的舊回覆。');
  await settle();
  await finishRequest(fakes, 0);
  assert.equal(fakes.playing().length, 1);
  // The old reply's second sentence is being generated ahead.
  assert.deepEqual(fakes.requests.map((r) => r.text), ['舊回覆第一句。', '舊回覆第二句。']);

  // The user sends u2 and a new reply starts streaming in the same update.
  const second = [
    ...first,
    { key: 'a2', running: true, runId: 'a2', text: '' },
  ];
  await render('chat-7', second, fakes, 'u2');
  assert.equal(fakes.playing().length, 0, 'the old reply stops');
  assert.equal(fakes.requests[1].signal.aborted, true, 'its prefetch is aborted');
  await fakes.stream('a1', '舊回覆第一句。舊回覆第二句。舊回覆第三句。');
  await fakes.stream('a2', '新的回答。');
  await settle();
  assert.deepEqual(
    fakes.requests.slice(2).map((r) => r.text),
    ['新的回答。'],
    'the new answer is read next; the rest of the old turn is dropped',
  );

  // The same turn key again (the optimistic message confirmed): no restart.
  await finishRequest(fakes, 2);
  assert.equal(fakes.playing().length, 1);
  await render('chat-7', second, fakes, 'u2');
  assert.equal(fakes.playing().length, 1, 'a re-render with the same turn keeps reading');
}

// 8. A new message also drops old replies that have not been read yet:
//    still thinking (macOS, no full sentence) or waiting to be complete
//    (Voicebox), including a second member still thinking.
for (const engine of ['macos', 'voicebox-0.6B'] as const) {
  const fakes = makeFakes();
  await set({ muted: false, auto: true, engine, profileId: 'p1' });
  await render('chat-8', history, fakes, 'u1');
  const first = [
    ...history,
    { key: 'a1', running: true, runId: 'a1', text: '' },
    { key: 'b1', running: true, runId: 'b1', text: '' },
  ];
  await render('chat-8', first, fakes, 'u1');
  // a1 has half a sentence (macOS) or is not complete (Voicebox); b1 is silent.
  await fakes.stream('a1', engine === 'macos' ? '還在想' : '一句完整的話。還在');
  await settle();
  assert.equal(fakes.requests.length, 0, engine + ': nothing to read yet');

  // The user sends u2; a new reply starts.
  const second = [...first, { key: 'a2', running: true, runId: 'a2', text: '' }];
  await render('chat-8', second, fakes, 'u2');
  // The old replies finish after the new turn began.
  await fakes.stream('a1', '還在想的舊回答。');
  await fakes.stream('b1', '另一位的舊回答。');
  const finishedOld = [
    ...history,
    { key: 'a1', running: false, runId: 'a1', text: '還在想的舊回答。' },
    { key: 'b1', running: false, runId: 'b1', text: '另一位的舊回答。' },
    { key: 'a2', running: true, runId: 'a2', text: '' },
  ];
  await render('chat-8', finishedOld, fakes, 'u2');
  await fakes.stream('a2', '新的回答。');
  const done = [
    ...finishedOld.slice(0, -1),
    { key: 'a2', running: false, runId: 'a2', text: '新的回答。' },
  ];
  await render('chat-8', done, fakes, 'u2');
  await settle();
  assert.deepEqual(
    fakes.requests.map((r) => r.text),
    ['新的回答。'],
    engine + ': only the new answer is read',
  );
}

// 6. The settings page's test button obeys mute.
{
  let tester: ReturnType<typeof useSpeechTest> | null = null;
  function TestHarness({ fakes }: { fakes: ReturnType<typeof makeFakes> }) {
    tester = useSpeechTest(fakes.deps);
    return null;
  }
  const renderTest = (fakes: ReturnType<typeof makeFakes>) =>
    act(async () => root.render(<TestHarness key={`t${fakes.id}`} fakes={fakes} />));

  // Muted: pressing Test generates nothing.
  const muted = makeFakes();
  await set({ muted: true, engine: 'macos' });
  await renderTest(muted);
  await act(async () => void tester!.start('試聽。'));
  await settle();
  assert.equal(muted.requests.length, 0, 'no test while muted');
  assert.equal(tester!.testing, false);

  // Muting while the test is generating: aborted, late audio never plays.
  const generating = makeFakes();
  await set({ muted: false });
  await renderTest(generating);
  await act(async () => void tester!.start('試聽。'));
  await settle();
  assert.equal(generating.requests.length, 1);
  assert.equal(tester!.testing, true);
  await set({ muted: true });
  assert.equal(generating.requests[0].signal.aborted, true);
  assert.equal(tester!.testing, false);
  await finishRequest(generating, 0);
  assert.equal(generating.audios.length, 0, 'late test audio is dropped');

  // Muting while the test is playing: stops at once.
  const playing = makeFakes();
  await set({ muted: false });
  await renderTest(playing);
  await act(async () => void tester!.start('試聽。'));
  await settle();
  await finishRequest(playing, 0);
  assert.equal(playing.playing().length, 1);
  await set({ muted: true });
  assert.equal(playing.playing().length, 0, 'test playback stops when muted');
  assert.equal(tester!.testing, false);
}

await act(async () => root.unmount());
console.log('useSpeech tests passed');
