// Run with: pnpm exec tsx src/lib/voicebox.readAloud.test.tsx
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

const {
  VOICEBOX_SETTINGS_KEY,
  saveVoiceboxSettings,
  useReadAloud,
} = await import('./voicebox');
type Deps = import('./voicebox').ReadAloudDeps;

const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
};

class FakeAudio {
  playing = false;
  paused = 0;
  ended: Array<() => void> = [];
  addEventListener = (_type: 'ended', listener: () => void) => {
    this.ended.push(listener);
  };
  play = async () => {
    this.playing = true;
  };
  pause = () => {
    this.playing = false;
    this.paused += 1;
  };
}

const makeDeps = () => {
  const pending: Array<{ signal?: AbortSignal; done: ReturnType<typeof deferred<Blob>> }> = [];
  const audios: FakeAudio[] = [];
  let released = 0;
  const deps: Deps = {
    speak: (_request, signal) => {
      const done = deferred<Blob>();
      pending.push({ signal, done });
      return done.promise;
    },
    createAudio: () => {
      const audio = new FakeAudio();
      audios.push(audio);
      return { audio, release: () => void (released += 1) };
    },
  };
  return { deps, pending, audios, released: () => released };
};

type Reader = ReturnType<typeof useReadAloud>;
let reader: Reader | null = null;

function Harness({ scope, deps }: { scope: string; deps: Deps }) {
  reader = useReadAloud(() => undefined, { scope, deps });
  return null;
}

const enable = (enabled: boolean) =>
  act(() => saveVoiceboxSettings({ enabled, profileId: 'p1', language: 'auto' }));

const flush = () => act(async () => {
  await Promise.resolve();
  await Promise.resolve();
});

const container = document.getElementById('root')!;
const root = createRoot(container);
window.localStorage.removeItem(VOICEBOX_SETTINGS_KEY);
await enable(true);

// 1. Switching chats while the speech is still generating: it never plays.
{
  const fake = makeDeps();
  await act(async () => root.render(<Harness scope="chat-a" deps={fake.deps} />));
  await act(async () => {
    void reader!.toggle('m1', '你好');
  });
  assert.equal(reader!.activeId, 'm1');
  assert.equal(reader!.loading, true);
  assert.equal(fake.pending.length, 1);

  await act(async () => root.render(<Harness scope="chat-b" deps={fake.deps} />));
  assert.equal(fake.pending[0].signal?.aborted, true, 'request aborted on chat switch');
  assert.equal(reader!.activeId, null);

  fake.pending[0].done.resolve(new Blob(['wav']));
  await flush();
  assert.equal(fake.audios.length, 0, 'late audio is never created');
  assert.equal(reader!.activeId, null);
}

// 2. Switching chats while playing: the audio stops.
{
  const fake = makeDeps();
  await act(async () => root.render(<Harness scope="chat-c" deps={fake.deps} />));
  await act(async () => {
    void reader!.toggle('m2', 'hello');
  });
  fake.pending[0].done.resolve(new Blob(['wav']));
  await flush();
  assert.equal(fake.audios[0].playing, true);
  assert.equal(reader!.loading, false);

  await act(async () => root.render(<Harness scope="chat-d" deps={fake.deps} />));
  assert.equal(fake.audios[0].playing, false, 'paused on chat switch');
  assert.equal(fake.released(), 1);
  assert.equal(reader!.activeId, null);
}

// 3. Switching the feature off while playing: the audio stops.
{
  const fake = makeDeps();
  await act(async () => root.render(<Harness scope="chat-e" deps={fake.deps} />));
  await act(async () => {
    void reader!.toggle('m3', 'hello');
  });
  fake.pending[0].done.resolve(new Blob(['wav']));
  await flush();
  assert.equal(fake.audios[0].playing, true);

  await enable(false);
  assert.equal(reader!.enabled, false);
  assert.equal(fake.audios[0].playing, false, 'paused when switched off');
  assert.equal(reader!.activeId, null);

  // And while off, toggle does nothing.
  await act(async () => {
    void reader!.toggle('m4', 'hello');
  });
  assert.equal(fake.pending.length, 1);
  await enable(true);
}

// 4. Switching the feature off while generating: it never plays.
{
  const fake = makeDeps();
  await act(async () => root.render(<Harness scope="chat-f" deps={fake.deps} />));
  await act(async () => {
    void reader!.toggle('m5', 'hello');
  });
  await enable(false);
  assert.equal(fake.pending[0].signal?.aborted, true);
  fake.pending[0].done.resolve(new Blob(['wav']));
  await flush();
  assert.equal(fake.audios.length, 0);
  await enable(true);
}

// 5. Same chat, second click stops; a playthrough ends by itself.
{
  const fake = makeDeps();
  await act(async () => root.render(<Harness scope="chat-g" deps={fake.deps} />));
  await act(async () => {
    void reader!.toggle('m6', 'hello');
  });
  fake.pending[0].done.resolve(new Blob(['wav']));
  await flush();
  await act(async () => {
    void reader!.toggle('m6', 'hello');
  });
  assert.equal(fake.audios[0].playing, false);
  assert.equal(reader!.activeId, null);
  assert.equal(fake.pending.length, 1, 'second click does not start again');

  await act(async () => {
    void reader!.toggle('m7', 'hello');
  });
  fake.pending[1].done.resolve(new Blob(['wav']));
  await flush();
  await act(async () => fake.audios[1].ended.forEach((listener) => listener()));
  assert.equal(reader!.activeId, null);
}

await act(async () => root.unmount());
console.log('voicebox read-aloud tests passed');
