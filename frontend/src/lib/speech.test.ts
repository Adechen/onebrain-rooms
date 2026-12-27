// Run with: pnpm exec tsx src/lib/speech.test.ts
// Nothing here plays sound: audio is a fake and requests are intercepted.
import assert from 'node:assert/strict';
import {
  AutoReader,
  DEFAULT_SPEECH_SETTINGS,
  LEGACY_VOICEBOX_SETTINGS_KEY,
  SPEECH_SETTINGS_KEY,
  SpeechPlayer,
  applyLaunchMute,
  initSpeechSettings,
  resetSpeechSettingsRemote,
  isUserTarget,
  loadSpeechSettings,
  mergeShortSentences,
  parseSpeechSettings,
  splitSentences,
  synthesizeSpeech,
  updateSpeechSettings,
  type SpeechPlayerDeps,
} from './speech';

// ---- Settings --------------------------------------------------------------
assert.equal(DEFAULT_SPEECH_SETTINGS.muted, true, 'muted by default');
assert.equal(DEFAULT_SPEECH_SETTINGS.auto, false, 'auto-read off by default');
assert.equal(DEFAULT_SPEECH_SETTINGS.engine, 'macos');
assert.equal(DEFAULT_SPEECH_SETTINGS.macosVoice, 'Meijia');
assert.equal(DEFAULT_SPEECH_SETTINGS.muteOnLaunch, true, 'muted again on launch by default');
assert.equal(DEFAULT_SPEECH_SETTINGS.onlyToMe, true, 'only sends to the user by default');
assert.equal(DEFAULT_SPEECH_SETTINGS.rate, 1);
// Speed is kept between 1 and 1.5, in steps of 0.1.
assert.equal(parseSpeechSettings('{"rate":1.27}').rate, 1.3);
assert.equal(parseSpeechSettings('{"rate":3}').rate, 1.5);
assert.equal(parseSpeechSettings('{"rate":0.5}').rate, 1);
assert.equal(parseSpeechSettings('{"rate":"fast"}').rate, 1);
assert.deepEqual(parseSpeechSettings(null), DEFAULT_SPEECH_SETTINGS);
assert.deepEqual(parseSpeechSettings('[1]'), DEFAULT_SPEECH_SETTINGS);
assert.deepEqual(
  parseSpeechSettings('{"muted":"no","engine":"espeak","macosVoice":" ","language":"de","auto":1}'),
  DEFAULT_SPEECH_SETTINGS,
);
// The Voicebox-only version's voice is kept, but sound stays off.
assert.deepEqual(
  parseSpeechSettings(null, '{"enabled":true,"profileId":"p1","language":"zh"}'),
  { ...DEFAULT_SPEECH_SETTINGS, profileId: 'p1', language: 'zh' },
);

const store = new Map<string, string>();
const storage = {
  getItem: (key: string) => store.get(key) ?? null,
  setItem: (key: string, value: string) => void store.set(key, value),
};
store.set(LEGACY_VOICEBOX_SETTINGS_KEY, '{"profileId":"p1"}');
assert.equal(loadSpeechSettings(storage).profileId, 'p1');
updateSpeechSettings({ muted: false }, storage);
updateSpeechSettings({ engine: 'voicebox-1.7B' }, storage);
assert.deepEqual(loadSpeechSettings(storage), {
  ...DEFAULT_SPEECH_SETTINGS,
  profileId: 'p1',
  muted: false,
  engine: 'voicebox-1.7B',
});
assert.ok(store.has(SPEECH_SETTINGS_KEY));

// Opening the app mutes again, unless the user opted out.
applyLaunchMute(storage);
assert.equal(loadSpeechSettings(storage).muted, true, 'sound left on is off after launch');
updateSpeechSettings({ muted: false, muteOnLaunch: false }, storage);
applyLaunchMute(storage);
assert.equal(loadSpeechSettings(storage).muted, false, 'opted out: stays on');
updateSpeechSettings({ muteOnLaunch: true }, storage);

// Settings saved on the server survive the new, empty storage of each
// launch (the desktop app's server takes a new port every time).
{
  const makeStore = () => {
    const map = new Map<string, string>();
    return {
      map,
      getItem: (key: string) => map.get(key) ?? null,
      setItem: (key: string, value: string) => void map.set(key, value),
    };
  };
  const makeServer = (saved: unknown, failLoad = false) => {
    const saves: Array<Record<string, unknown>> = [];
    return {
      saves,
      load: async () => {
        if (failLoad) throw new Error('offline');
        return saved;
      },
      save: async (settings: object) => {
        saves.push({ ...settings });
      },
    };
  };

  // Saved settings are loaded; the launch mute still applies and is saved.
  const launch = makeStore();
  const server = makeServer({ muted: false, auto: true, macosVoice: 'system', rate: 1.3, engine: 'bogus' });
  await initSpeechSettings(server, launch);
  const loaded = loadSpeechSettings(launch);
  assert.equal(loaded.auto, true, 'auto-read is kept across launches');
  assert.equal(loaded.macosVoice, 'system');
  assert.equal(loaded.rate, 1.3);
  assert.equal(loaded.engine, 'macos', 'fields are checked when read');
  assert.equal(loaded.muted, true, 'muted again on launch');
  assert.equal(server.saves.at(-1)?.muted, true, 'and saved muted');
  // Every later change is saved on the server too.
  updateSpeechSettings({ rate: 1.5 }, launch);
  assert.equal(server.saves.at(-1)?.rate, 1.5);
  resetSpeechSettingsRemote();

  // Opted out of the launch mute: sound stays as it was left.
  const optedOut = makeStore();
  const keepOn = makeServer({ muted: false, muteOnLaunch: false });
  await initSpeechSettings(keepOn, optedOut);
  assert.equal(loadSpeechSettings(optedOut).muted, false);
  assert.equal(keepOn.saves.length, 0, 'nothing to save');
  resetSpeechSettingsRemote();

  // Nothing on the server yet: this page's settings are saved there.
  const first = makeStore();
  first.setItem(SPEECH_SETTINGS_KEY, JSON.stringify({ auto: true, muted: true }));
  const empty = makeServer(null);
  await initSpeechSettings(empty, first);
  assert.equal(empty.saves[0]?.auto, true);
  resetSpeechSettingsRemote();

  // Server unreachable: the page keeps its own settings, muted.
  const offline = makeStore();
  offline.setItem(SPEECH_SETTINGS_KEY, JSON.stringify({ auto: true, muted: false }));
  await initSpeechSettings(makeServer(null, true), offline);
  assert.equal(loadSpeechSettings(offline).auto, true);
  assert.equal(loadSpeechSettings(offline).muted, true);
  resetSpeechSettingsRemote();
}

// Recipients that mean the user.
assert.ok(isUserTarget('you') && isUserTarget('@You') && isUserTarget(' user '));
assert.ok(!isUserTarget('codex') && !isUserTarget(undefined) && !isUserTarget('yours'));

// ---- Sentences -------------------------------------------------------------
assert.deepEqual(splitSentences('第一句。第二句！還沒', false), ['第一句。', '第二句！']);
assert.deepEqual(splitSentences('第一句。第二句！還沒', true), ['第一句。', '第二句！', '還沒']);
assert.deepEqual(splitSentences('Version 3.5 is out. Next', false), ['Version 3.5 is out.']);
// A full stop at the very end may still be "3." of "3.5": wait while streaming.
assert.deepEqual(splitSentences('Pin 3.', false), []);
assert.deepEqual(splitSentences('Pin 3.', true), ['Pin 3.']);
assert.deepEqual(splitSentences('「好的。」接著\n下一行', true), ['「好的。」', '接著', '下一行']);
assert.deepEqual(splitSentences('  ', true), []);

// Short sentences are joined, except the first; parts never change once
// complete, so a streaming reply's parts only grow.
assert.deepEqual(mergeShortSentences(['好。', '一。', '二。', '這是一句足夠長的句子了吧。'], true, 10), [
  '好。',
  '一。 二。 這是一句足夠長的句子了吧。',
]);
assert.deepEqual(mergeShortSentences(['好。', '一。', '二。'], false, 10), ['好。'], 'a short last group waits');
assert.deepEqual(mergeShortSentences(['好。', '一。', '二。'], true, 10), ['好。', '一。 二。'], 'and is read at the end');
assert.deepEqual(mergeShortSentences(['好。', '一。'], true, 0), ['好。', '一。'], '0 turns merging off');
{
  const sentences = ['開頭。', '短。', '這一句比較長，超過門檻。', '又短。', '最後一句也夠長了喔對。'];
  let previous: string[] = [];
  for (let n = 1; n <= sentences.length; n += 1) {
    const parts = mergeShortSentences(sentences.slice(0, n), false, 8);
    assert.deepEqual(parts.slice(0, previous.length), previous, 'earlier parts never change');
    previous = parts;
  }
}

// ---- Player ----------------------------------------------------------------
const tick = async () => {
  for (let i = 0; i < 5; i += 1) await Promise.resolve();
};

class FakeAudio {
  playing = false;
  private listeners: Array<() => void> = [];
  constructor(public text: string) {}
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

const harness = (opts: { failOn?: string } = {}) => {
  const requests: Array<{ text: string; signal: AbortSignal; resolve: () => void; reject: (e: Error) => void }> = [];
  const audios: FakeAudio[] = [];
  const errors: unknown[] = [];
  const deps: SpeechPlayerDeps = {
    synthesize: (text, signal) =>
      new Promise<Blob>((resolve, reject) => {
        requests.push({
          text,
          signal,
          resolve: () => resolve(new Blob([text])),
          reject,
        });
        if (opts.failOn === text) reject(new Error('boom'));
      }),
    createAudio: (blob) => {
      const audio = new FakeAudio((blob as Blob & { size: number }).size ? String(requests.at(-1)?.text) : '');
      audios.push(audio);
      return { audio, release: () => undefined };
    },
    onError: (error) => errors.push(error),
  };
  const player = new SpeechPlayer(deps);
  /** Let the pending request finish and its audio start. */
  const finishRequest = async () => {
    const request = requests.find((r) => !('done' in r));
    assert.ok(request, 'a request is pending');
    Object.assign(request, { done: true });
    request.resolve();
    await tick();
  };
  const playing = () => audios.filter((audio) => audio.playing);
  return { player, requests, audios, errors, finishRequest, playing };
};

// Sentences of one reply play in order, one at a time, never twice; the
// next one is generated while the current one plays.
{
  const h = harness();
  h.player.offer('r1', ['一。'], false);
  await tick();
  assert.equal(h.requests.length, 1);
  assert.equal(h.player.getState().activeKey, 'r1');
  assert.equal(h.player.getState().loading, true);
  // The same sentences offered again (every streamed word) are not queued again.
  h.player.offer('r1', ['一。'], false);
  h.player.offer('r1', ['一。', '二。'], false);
  h.player.offer('r1', ['一。', '二。'], false);
  await h.finishRequest();
  assert.equal(h.playing().length, 1);
  assert.deepEqual(h.requests.map((r) => r.text), ['一。', '二。'], 'the next sentence is generated ahead');
  // The next one is ready before this one ends: it waits, never overlapping.
  await h.finishRequest();
  assert.equal(h.audios.length, 1);
  assert.equal(h.playing().length, 1);
  h.audios[0].end();
  await tick();
  assert.equal(h.audios.length, 2);
  assert.equal(h.audios[1].playing, true, 'plays right away');
  assert.equal(h.requests.length, 2, 'the prefetched audio is used, not asked again');
  h.audios[1].end();
  await tick();
  // Not final: waits for more rather than finishing the reply.
  assert.equal(h.player.getState().activeKey, 'r1');
  h.player.offer('r1', ['一。', '二。', '三。'], true);
  await tick();
  await h.finishRequest();
  h.audios[2].end();
  await tick();
  assert.deepEqual(h.requests.map((r) => r.text), ['一。', '二。', '三。']);
  assert.equal(h.player.getState().activeKey, null);
  // Finished replies are not read again.
  h.player.offer('r1', ['一。', '二。', '三。'], true);
  await tick();
  assert.equal(h.requests.length, 3);
}

// Two members replying at once: one reply after the other, no overlap; the
// prefetch follows the same order.
{
  const h = harness();
  h.player.offer('a', ['A1。'], false);
  h.player.offer('b', ['B1。', 'B2。'], true);
  h.player.offer('a', ['A1。', 'A2。'], true);
  for (let i = 0; i < 6; i += 1) {
    await tick();
    for (const request of h.requests) request.resolve();
    await tick();
    assert.ok(h.playing().length <= 1, 'never two at once');
    h.playing()[0]?.end();
  }
  await tick();
  assert.deepEqual(h.requests.map((r) => r.text), ['A1。', 'A2。', 'B1。', 'B2。']);
  assert.equal(h.audios.length, 4);
  assert.equal(h.player.getState().activeKey, null);
}

// Cancel while generating: the request is aborted and its audio never plays.
{
  const h = harness();
  h.player.offer('r', ['一。', '二。'], true);
  await tick();
  h.player.cancelAll();
  assert.equal(h.requests[0].signal.aborted, true);
  assert.deepEqual(h.player.getState(), { activeKey: null, loading: false });
  h.requests[0].resolve();
  await tick();
  assert.equal(h.audios.length, 0, 'late audio is dropped');
  assert.equal(h.requests.length, 1, 'the queue is cleared');
  // A cancelled reply is not picked up again by auto-read...
  h.player.offer('r', ['一。', '二。', '三。'], true);
  await tick();
  assert.equal(h.requests.length, 1);
  // ...but can be played on request.
  h.player.playNow('r', ['一。']);
  await tick();
  assert.equal(h.requests.length, 2);
}

// Cancel while playing: it stops at once, the prefetched next sentence is
// aborted and the queue is cleared.
{
  const h = harness();
  h.player.offer('r', ['一。', '二。'], true);
  h.player.offer('s', ['三。'], true);
  await tick();
  await h.finishRequest();
  assert.equal(h.audios[0].playing, true);
  assert.equal(h.requests.length, 2, 'the next sentence is being generated');
  h.player.cancelAll();
  assert.equal(h.audios[0].playing, false);
  assert.equal(h.requests[1].signal.aborted, true, 'the prefetch is aborted');
  h.requests[1].resolve();
  await tick();
  assert.equal(h.audios.length, 1, 'prefetched audio never plays');
  assert.equal(h.requests.length, 2);
  assert.equal(h.player.getState().activeKey, null);
}

// A whole reply offered at once (manual read-aloud): the second sentence is
// generated as soon as the first starts playing, not after it ends.
{
  const h = harness();
  h.player.offer('r', ['一。', '二。'], true);
  await tick();
  assert.equal(h.requests.length, 1, 'one at a time until playback starts');
  await h.finishRequest();
  assert.equal(h.audios[0].playing, true);
  assert.deepEqual(h.requests.map((r) => r.text), ['一。', '二。']);
}

// The last sentence of one reply prefetches the first of the next reply.
{
  const h = harness();
  h.player.offer('a', ['A。'], true);
  h.player.offer('b', ['B。'], true);
  await tick();
  await h.finishRequest();
  assert.deepEqual(h.requests.map((r) => r.text), ['A。', 'B。']);
}

// A failed sentence skips the rest of that reply and reports once.
{
  const h = harness({ failOn: '壞。' });
  h.player.offer('r', ['壞。', '後面。'], true);
  h.player.offer('s', ['下一則。'], true);
  await tick();
  await tick();
  assert.equal(h.errors.length, 1);
  assert.equal(h.requests.at(-1)!.text, '下一則。');
}

// ---- Auto-read -------------------------------------------------------------
{
  const reader = new AutoReader();
  const history = [{ key: 'old', running: false, text: '舊的。' }];
  // Off: nothing offered.
  assert.deepEqual(reader.observe(history, false), []);
  // Turned on: what is here is old, even a reply already running.
  const atOn = [...history, { key: 'mid', running: true, text: '已經在跑。' }];
  assert.deepEqual(reader.observe(atOn, true), []);
  assert.deepEqual(reader.observe(atOn, true), []);
  // A new reply seen running is followed until it finishes.
  const live = [...atOn, { key: 'new', running: true, text: '新的。' }];
  assert.deepEqual(reader.observe(live, true), [{ key: 'new', text: '新的。', final: false }]);
  const done = [...atOn, { key: 'new', running: false, text: '新的。完成。' }];
  assert.deepEqual(reader.observe(done, true), [{ key: 'new', text: '新的。完成。', final: true }]);
  assert.deepEqual(reader.observe(done, true), [], 'offered once when final');

  // Muted while a reply streams, then unmuted: the backlog is not read.
  const during = [...done, { key: 'muted', running: true, text: '靜音中。' }];
  assert.deepEqual(reader.observe(during, false), []);
  assert.deepEqual(reader.observe(during, true), []);
  const after = [...done, { key: 'muted', running: false, text: '靜音中。完成。' }];
  assert.deepEqual(reader.observe(after, true), []);
  // Replies starting after unmuting are read again.
  const next = [...after, { key: 'next', running: true, text: '下一則。' }];
  assert.equal(reader.observe(next, true).length, 1);

  // Another chat: its history loads finished and is never read.
  reader.reset();
  assert.deepEqual(reader.observe([], true), []);
  const loaded = [{ key: 'h1', running: false, text: '歷史。' }, { key: 'h2', running: false, text: '歷史。' }];
  assert.deepEqual(reader.observe(loaded, true), []);
}

// A new turn drops followed replies that have not said anything yet.
{
  const reader = new AutoReader();
  reader.observe([], true);
  const thinking = [{ key: 'old', running: true, text: '' }];
  assert.deepEqual(reader.observe(thinking, true), [{ key: 'old', text: '', final: false }]);
  reader.newTurn();
  const later = [
    { key: 'old', running: false, text: '舊回答。' },
    { key: 'new', running: true, text: '新回答。' },
  ];
  assert.deepEqual(reader.observe(later, true), [{ key: 'new', text: '新回答。', final: false }]);
}

// ---- Engines: the model size is always sent; macOS uses its own route ----
{
  const calls: Array<{ url: string; body: Record<string, unknown> }> = [];
  const realFetch = globalThis.fetch;
  globalThis.fetch = (async (url: string, init?: RequestInit) => {
    calls.push({ url, body: JSON.parse(String(init?.body)) });
    return new Response(new Blob(['RIFF']), { status: 200, headers: { 'Content-Type': 'audio/wav' } });
  }) as typeof fetch;
  try {
    const signal = new AbortController().signal;
    const base = { ...DEFAULT_SPEECH_SETTINGS, profileId: 'p1' };
    await synthesizeSpeech('你好', { ...base, engine: 'macos', macosVoice: 'Flo (中文（台灣）)' }, signal);
    await synthesizeSpeech('你好', { ...base, engine: 'voicebox-0.6B' }, signal);
    await synthesizeSpeech('系統', { ...base, engine: 'macos', macosVoice: 'system' }, signal);
    await synthesizeSpeech('hello', { ...base, engine: 'voicebox-1.7B' }, signal);
    assert.deepEqual(calls, [
      { url: '/api/speech/macos', body: { text: '你好', voice: 'Flo (中文（台灣）)' } },
      { url: '/api/voicebox/speak', body: { text: '你好', profile_id: 'p1', language: 'zh', model_size: '0.6B' } },
      { url: '/api/speech/macos', body: { text: '系統', voice: 'system' } },
      { url: '/api/voicebox/speak', body: { text: 'hello', profile_id: 'p1', language: 'en', model_size: '1.7B' } },
    ]);
    await assert.rejects(
      synthesizeSpeech('hi', { ...base, profileId: '', engine: 'voicebox-0.6B' }, signal),
      (error: { reason?: string }) => error.reason === 'no-voice',
    );
  } finally {
    globalThis.fetch = realFetch;
  }
}

console.log('speech tests passed');
