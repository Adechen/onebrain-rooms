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
const { useSpeech, useSpeechTest, textSentToUser, speechParts } = await import('./useSpeech');
const { DEFAULT_LEXICON } = await import('./pronunciation');
const { liveStructuredSends } = await import('./streamingReply');
type Reply = import('./useSpeech').SpeechReply;
type Live = import('./useSpeech').LiveReplySource;
type Deps = NonNullable<import('./useSpeech').UseSpeechOptions['deps']>;

class FakeAudio {
  playing = false;
  playbackRate = 1;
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
  const requests: Array<{ text: string; signal: AbortSignal; resolve: () => void; resolved?: boolean }> = [];
  const audios: FakeAudio[] = [];
  const deps: Deps = {
    synthesize: (text, signal) =>
      new Promise<Blob>((resolve) => {
        const request: (typeof requests)[number] = {
          text,
          signal,
          resolve: () => {
            request.resolved = true;
            resolve(new Blob([text]));
          },
        };
        requests.push(request);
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
  // The real rule for protocol replies: only sends to the user, when asked.
  const protocolLive: Live = {
    subscribe: live.subscribe,
    text: (runId, onlyToMe) => {
      const sends = liveStructuredSends(texts.get(runId) ?? '');
      if (sends === null) return null;
      return onlyToMe
        ? textSentToUser(sends)
        : sends.map((send) => send.content).join('\n\n');
    },
  };
  const stream = (runId: string, text: string) =>
    act(async () => {
      texts.set(runId, text);
      listeners.forEach((listener) => listener());
    });
  return {
    id,
    deps,
    live,
    protocolLive,
    requests,
    audios,
    stream,
    playing: () => audios.filter((a) => a.playing),
  };
};

type Speech = ReturnType<typeof useSpeech>;
let speech: Speech | null = null;
interface HarnessOptions {
  /** Read live text with the real protocol rule. */
  protocol?: boolean;
  /** Short-sentence merging; off (0) unless a scenario tests it. */
  minPartChars?: number;
}
function Harness(props: {
  scope: string;
  replies: Reply[];
  fakes: ReturnType<typeof makeFakes>;
  turn?: string;
  options?: HarnessOptions;
}) {
  speech = useSpeech({
    scope: props.scope,
    turnKey: props.turn ?? null,
    replies: props.replies,
    live: props.options?.protocol ? props.fakes.protocolLive : props.fakes.live,
    deps: props.fakes.deps,
    minPartChars: props.options?.minPartChars ?? 0,
  });
  return null;
}

const root = createRoot(document.getElementById('root')!);
const render = (
  scope: string,
  replies: Reply[],
  fakes: ReturnType<typeof makeFakes>,
  turn?: string,
  options?: HarnessOptions,
) =>
  // A fresh hook per scenario (the player keeps the deps it was made with).
  act(async () =>
    root.render(
      <Harness key={fakes.id} scope={scope} replies={replies} fakes={fakes} turn={turn} options={options} />,
    ),
  );
const settle = () =>
  act(async () => {
    for (let i = 0; i < 6; i += 1) await Promise.resolve();
  });
const set = (patch: Parameters<typeof updateSpeechSettings>[0]) => act(async () => void updateSpeechSettings(patch));
const finishRequest = async (fakes: ReturnType<typeof makeFakes>, index: number) => {
  await act(async () => fakes.requests[index].resolve());
  await settle();
};
/** Generate and play to the end everything queued; the texts generated. */
const drain = async (fakes: ReturnType<typeof makeFakes>) => {
  for (let round = 0; round < 2000; round += 1) {
    const pending = fakes.requests.filter((r) => !r.resolved && !r.signal.aborted);
    const playing = fakes.playing();
    if (pending.length === 0 && playing.length === 0) break;
    await act(async () => {
      pending.forEach((r) => r.resolve());
      playing.forEach((a) => a.end());
    });
    await settle();
  }
  return fakes.requests.filter((r) => !r.signal.aborted).map((r) => r.text);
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

// 4. Voicebox reads the first sentence at once, then a sentence or two at a
//    time (parts of 40+ characters) generated ahead; changing the model
//    stops reading.
{
  const fakes = makeFakes();
  await set({ muted: false, auto: true, engine: 'voicebox-0.6B', profileId: 'p1' });
  await render('chat-5', history, fakes);
  const running = [...history, { key: 'run-5', running: true, runId: 'run-5', text: '' }];
  await render('chat-5', running, fakes);
  await fakes.stream('run-5', '第一句。第二句。');
  await settle();
  assert.deepEqual(fakes.requests.map((r) => r.text), ['第一句。'], 'the first sentence goes at once');
  await set({ engine: 'voicebox-1.7B' });
  assert.equal(fakes.requests[0].signal.aborted, true, 'model change stops reading');

  // A long reply: sentences are gathered into parts of 40+ characters.
  const long = [
    '開頭先說結論。',
    '第一段說明這次修改的背景與原因，讓聽的人知道為什麼要這樣做比較好。',
    '第二段描述實際做了哪些調整，以及每一項調整對使用者的影響是什麼。',
    '第三段補充測試的方式與結果，確認沒有破壞原本已經正常運作的功能。',
    '最後一句。',
  ];
  const next = [...running, { key: 'run-6', running: true, runId: 'run-6', text: '' }];
  await render('chat-5', next, fakes, 'u-long');
  await fakes.stream('run-6', long.join(''));
  const finished = [...running.slice(0, -1), { key: 'run-6', running: false, runId: 'run-6', text: long.join('') }];
  await render('chat-5', finished, fakes, 'u-long');
  const read = (await drain(fakes)).filter((text) => text !== '第一句。');
  assert.deepEqual(read, [long[0], `${long[1]} ${long[2]}`, `${long[3]} ${long[4]}`]);
  assert.ok(Array.from(read[1]).length >= 40);
  await set({ engine: 'macos' });
}

// 4b. Past 5000 characters nothing is cut: a long script is read to its last
//     sentence, every request within the server's limit, nothing repeated;
//     by hand and as it streams, with and without punctuation.
{
  const sentences = Array.from({ length: 230 }, (_, i) => `這是演講稿的第${i}句，內容是用來測試長文完整性的句子。`);
  const script = sentences.join('') + '收尾。';
  assert.ok(Array.from(script).length > 6000);
  const noPunctuation = '沒有標點的長稿'.repeat(900) + '收尾';
  const check = (texts: string[], whole: string, label: string) => {
    assert.ok(texts.every((text) => Array.from(text).length <= 5000), label + ': within the limit');
    assert.equal(texts.join('').replace(/ /g, ''), whole, label + ': all of it, once, in order');
  };
  for (const engine of ['macos', 'voicebox-0.6B'] as const) {
    // By hand.
    for (const [whole, label] of [[script, 'script'], [noPunctuation, 'no punctuation']] as const) {
      const fakes = makeFakes();
      await set({ muted: false, auto: false, manual: true, engine, profileId: 'p1' });
      await render('chat-long', history, fakes, 'u1', { minPartChars: 16 });
      await act(async () => speech!.toggle('script', whole));
      check(await drain(fakes), whole, `${engine} manual ${label}`);
    }
    // As it streams.
    const fakes = makeFakes();
    await set({ muted: false, auto: true, engine, profileId: 'p1' });
    await render('chat-long', history, fakes, 'u1', { minPartChars: 16 });
    await render('chat-long', [...history, { key: 'r-long', running: true, runId: 'r-long', text: '' }], fakes, 'u1', { minPartChars: 16 });
    for (let n = 997; n < script.length; n += 997) await fakes.stream('r-long', script.slice(0, n));
    await fakes.stream('r-long', script);
    await render('chat-long', [...history, { key: 'r-long', running: false, runId: 'r-long', text: script }], fakes, 'u1', { minPartChars: 16 });
    check(await drain(fakes), script, `${engine} streamed script`);
  }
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
  // a1 has half a sentence; b1 is silent.
  await fakes.stream('a1', '還在想');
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

// 9. Only what is sent to the user: sends to other members are skipped while
//    the reply streams (a send counts once its recipient has arrived), and
//    the whole send to the user is read even when the run's first saved
//    message is the one to another member.
{
  const fakes = makeFakes();
  const opts = { protocol: true };
  await set({ muted: false, auto: true, engine: 'macos', onlyToMe: true });
  await render('chat-9', history, fakes, 'u1', opts);
  const running: Reply[] = [...history, { key: 'r9', running: true, runId: 'r9', text: '' }];
  await render('chat-9', running, fakes, 'u1', opts);
  const toCodex = '{"type":"send","to":"codex","content":"請審查 5e547c7。第二點。"}';
  const toYou = '{"type":"send","to":"you","content":"已完成。最後一句沒有句號"}';
  const late = '{"type":"send","content":"收件人寫在後面。","to":"you"}';
  await fakes.stream('r9', `[${toCodex},{"type":"send","to":"you","content":"已完成。最後`);
  await settle();
  assert.deepEqual(fakes.requests.map((r) => r.text), ['已完成。'], 'the send to codex is not read');
  await fakes.stream('r9', `[${toCodex},${toYou},{"type":"send","content":"收件人寫在後面。"`);
  await settle();
  // A complete send's last sentence is read without waiting for the run to end.
  assert.deepEqual(await drain(fakes), ['已完成。', '最後一句沒有句號']);
  assert.ok(
    !fakes.requests.some((r) => r.text.includes('收件人')),
    'a send is not read before its recipient arrives',
  );
  await fakes.stream('r9', `[${toCodex},${toYou},${late},{"type":"conclusion","content":"完成"}]`);
  // The saved messages arrive one at a time; the first is the one to codex.
  const firstSaved: Reply[] = [
    ...history,
    { key: 'r9', running: false, runId: 'r9', to: 'codex', text: '@codex 請審查 5e547c7。第二點。' },
  ];
  await render('chat-9', firstSaved, fakes, 'u1', opts);
  const allSaved: Reply[] = [
    ...firstSaved,
    { key: 'r9', running: false, runId: 'r9', to: 'you', text: '@you 已完成。最後一句沒有句號' },
    { key: 'r9', running: false, runId: 'r9', to: 'you', text: '@you 收件人寫在後面。' },
  ];
  await render('chat-9', allSaved, fakes, 'u1', opts);
  assert.deepEqual(await drain(fakes), ['已完成。', '最後一句沒有句號', '收件人寫在後面。']);

  // Without a stream to go by (it was missed), the saved recipients decide.
  const unstreamed: Reply[] = [...allSaved, { key: 'r12', running: true, runId: 'r12', text: '' }];
  await render('chat-9', unstreamed, fakes, 'u1', opts);
  const unstreamedSaved: Reply[] = [
    ...allSaved,
    { key: 'r12', running: false, runId: 'r12', to: 'codex', text: '@codex 給審查者。' },
    { key: 'r12', running: false, runId: 'r12', to: 'you', text: '@you 給你的。' },
  ];
  await render('chat-9', unstreamedSaved, fakes, 'u1', opts);
  assert.deepEqual((await drain(fakes)).slice(3), ['給你的。']);

  // Turned off: everything the run sends is read.
  await set({ onlyToMe: false });
  const next: Reply[] = [...unstreamedSaved, { key: 'r10', running: true, runId: 'r10', text: '' }];
  await render('chat-9', next, fakes, 'u2', opts);
  await fakes.stream('r10', `[${toCodex}`);
  await settle();
  assert.equal(fakes.requests.at(-1)!.text, '請審查 。', 'sends to members are read when the filter is off');
  await set({ onlyToMe: true });
}

// 9b. With short sentences joined, the send to the user's short last group
//     is still read when the run's first saved message is to another member.
{
  const fakes = makeFakes();
  const opts = { protocol: true, minPartChars: 16 };
  await set({ muted: false, auto: true, engine: 'macos', onlyToMe: true });
  await render('chat-9b', history, fakes, 'u1', opts);
  await render('chat-9b', [...history, { key: 'r13', running: true, runId: 'r13', text: '' }], fakes, 'u1', opts);
  await fakes.stream(
    'r13',
    '[{"type":"send","to":"you","content":"開頭。這是一句足夠長的中間句子喔對吧。短尾。"},{"type":"send","to":"codex","content":"審查"}]',
  );
  await render(
    'chat-9b',
    [...history, { key: 'r13', running: false, runId: 'r13', to: 'codex', text: '@codex 審查' }],
    fakes,
    'u1',
    opts,
  );
  assert.deepEqual(await drain(fakes), ['開頭。', '這是一句足夠長的中間句子喔對吧。', '短尾。']);
}

// 9c. Turning the filter on mid-reply: what was streamed without it (sends
//     to other members) never stands in for the finished reply.
{
  const fakes = makeFakes();
  const opts = { protocol: true };
  await set({ muted: false, auto: true, engine: 'voicebox-0.6B', profileId: 'p1', onlyToMe: false });
  await render('chat-9c', history, fakes, 'u1', opts);
  await render('chat-9c', [...history, { key: 'r14', running: true, runId: 'r14', text: '' }], fakes, 'u1', opts);
  await fakes.stream('r14', '[{"type":"send","to":"codex","content":"內部討論還沒講完');
  await settle();
  assert.equal(fakes.requests.length, 0, 'no full sentence yet');
  await set({ onlyToMe: true });
  await render(
    'chat-9c',
    [...history, { key: 'r14', running: false, runId: 'r14', to: 'codex', text: '@codex 內部討論，不該念出來。' }],
    fakes,
    'u1',
    opts,
  );
  assert.deepEqual(await drain(fakes), [], 'nothing meant for codex is generated');
  await set({ engine: 'macos' });
}

// 10. Speed applies to new audio and at once to what is playing.
{
  const fakes = makeFakes();
  await set({ muted: false, auto: false, manual: true, engine: 'macos', rate: 1.3 });
  await render('chat-10', history, fakes);
  await act(async () => speech!.toggle('old', '以前的回覆。'));
  await finishRequest(fakes, 0);
  assert.equal(fakes.audios[0].playbackRate, 1.3);
  await set({ rate: 1.5 });
  assert.equal(fakes.audios[0].playbackRate, 1.5, 'the playing audio speeds up');
  await set({ rate: 1 });
}

// 11. Short sentences are read together, except the first; a reply still
//     streaming keeps a short last group until more comes.
{
  const fakes = makeFakes();
  const opts = { minPartChars: 16 };
  await set({ muted: false, auto: true, engine: 'macos' });
  await render('chat-11', history, fakes, 'u1', opts);
  const running: Reply[] = [...history, { key: 'r11', running: true, runId: 'r11', text: '' }];
  await render('chat-11', running, fakes, 'u1', opts);
  await fakes.stream('r11', '好。短句一。短句二。');
  await settle();
  assert.deepEqual(fakes.requests.map((r) => r.text), ['好。'], 'the first sentence goes alone, at once');
  await fakes.stream('r11', '好。短句一。短句二。這一句比較長一點點了。結尾。');
  const finished: Reply[] = [
    ...history,
    { key: 'r11', running: false, runId: 'r11', text: '好。短句一。短句二。這一句比較長一點點了。結尾。' },
  ];
  await render('chat-11', finished, fakes, 'u1', opts);
  assert.deepEqual(await drain(fakes), ['好。', '短句一。 短句二。 這一句比較長一點點了。', '結尾。']);
}

// 12. The pronunciation dictionary applies by hand and as a reply streams;
//     a term at the end of a line is said once the line ends. Editing the
//     dictionary stops reading; other setting changes do not.
{
  const fakes = makeFakes();
  await set({ muted: false, auto: true, manual: true, engine: 'macos', spellAcronyms: true });
  await render('chat-12', history, fakes);
  await act(async () => speech!.toggle('old', '換 LDO。'));
  await settle();
  assert.equal(fakes.requests[0].text, '換 L D O。');
  await act(async () => speech!.toggle('old', '換 LDO。'));
  const running: Reply[] = [...history, { key: 'r12', running: true, runId: 'r12', text: '' }];
  await render('chat-12', running, fakes);
  await fakes.stream('r12', '主控用 STM32');
  await settle();
  assert.equal(fakes.requests.length, 1, 'no full sentence yet');
  await fakes.stream('r12', '主控用 STM32\n');
  await settle();
  assert.equal(fakes.requests[1].text, '主控用 S T M 三十二');
  await set({ rate: 1.2 });
  assert.equal(fakes.requests[1].signal.aborted, false, 'a speed change keeps reading');
  await set({ lexicon: [{ term: 'STM32', say: '意法' }] });
  assert.equal(fakes.requests[1].signal.aborted, true, 'a dictionary change stops reading');
  await set({ rate: 1, spellAcronyms: false });
  await act(async () => speech!.toggle('old', '換 LDO 與 STM32。'));
  await settle();
  assert.equal(fakes.requests.at(-1)!.text, '換 LDO 與 意法。');
  await act(async () => speech!.toggle('old', '換 LDO 與 STM32。'));
}

// 12b. A long sentence is never cut inside a word still being written, so
//      a part once read never changes, whatever the term turns out to be.
{
  const parts = (text: string, final: boolean, lexicon = DEFAULT_LEXICON, min = 0) =>
    speechParts(text, final, { engine: 'macos', lexicon, spellAcronyms: true }, min);
  const lead = '甲'.repeat(198);
  assert.deepEqual(parts(`${lead}ST`, false), [], 'ST may still become STM32');
  assert.deepEqual(parts(`${lead}STM32`, false), []);
  assert.equal(parts(`${lead}STM32。`, true).join(''), `${lead}ST M 三十二。`, 'nothing read twice');
  const chip = [{ term: 'STM32', say: '晶片' }];
  assert.deepEqual(parts(`${lead}ST`, false, chip), []);
  assert.equal(parts(`${lead}STM32。`, true, chip).join(''), `${lead}晶片。`, 'never the half-written ST');
  // Every streamed prefix gives parts the finished text begins with.
  const script =
    `${'說明'.repeat(95)}主控 STM32F4 接 LDO 與 MOSFET，${'乙'.repeat(150)}再用 I2C 和 UART 連到 PCB。` +
    `${'丙'.repeat(190)}最後是 STM32。短句。\n下一行 BOM 清單`;
  for (const [lexicon, min] of [[DEFAULT_LEXICON, 0], [chip, 16], [[{ term: 'A B', say: '長' }, { term: 'A', say: '短' }], 40]] as const) {
    const text = `${script} A B 與 A C 結束。`;
    const final = parts(text, true, lexicon, min);
    for (let end = 1; end < text.length; end += 1) {
      const now = parts(text.slice(0, end), false, lexicon, min);
      assert.deepEqual(now, final.slice(0, now.length), `parts at ${end} (min ${min}) are kept`);
    }
  }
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
