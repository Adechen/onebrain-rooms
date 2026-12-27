// Run with: pnpm exec tsx src/lib/useSpeechExport.test.tsx
// Nothing here plays sound or writes files: synthesis and saving are fakes.
import assert from 'node:assert/strict';
import { JSDOM } from 'jsdom';
import React, { act } from 'react';
import { createRoot } from 'react-dom/client';

const dom = new JSDOM('<!doctype html><div id="root"></div>', { url: 'http://localhost' });
Object.assign(globalThis, {
  window: dom.window,
  document: dom.window.document,
  HTMLElement: dom.window.HTMLElement,
  IS_REACT_ACT_ENVIRONMENT: true,
});

const { SpeechError } = await import('./speech');
const { useSpeechExport } = await import('./useSpeechExport');
type Options = import('./useSpeechExport').UseSpeechExportOptions;
type Hook = ReturnType<typeof useSpeechExport>;

/** A 16-bit WAV of `n` samples at 100 Hz. */
const wav = (n: number) => {
  const bytes = new Uint8Array(44 + n * 2);
  const view = new DataView(bytes.buffer);
  const ascii = (at: number, text: string) => [...text].forEach((c, i) => (bytes[at + i] = c.charCodeAt(0)));
  ascii(0, 'RIFF');
  view.setUint32(4, 36 + n * 2, true);
  ascii(8, 'WAVE');
  ascii(12, 'fmt ');
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, 100, true);
  view.setUint32(28, 200, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  ascii(36, 'data');
  view.setUint32(40, n * 2, true);
  return new Blob([bytes]);
};

/** Synthesis that waits until each request is finished by the test. */
const makeSynth = () => {
  const pending: { text: string; signal: AbortSignal; finish: (error?: Error) => void }[] = [];
  const synthesize = (text: string, signal: AbortSignal) =>
    new Promise<Blob>((resolve, reject) => {
      pending.push({ text, signal, finish: (error) => (error ? reject(error) : resolve(wav(10))) });
    });
  return { pending, synthesize };
};

const settle = async () => {
  for (let i = 0; i < 10; i += 1) await act(async () => await Promise.resolve());
};

let hook: Hook | null = null;
const Harness = ({ options }: { options: Options }) => {
  hook = useSpeechExport(options);
  return null;
};
const root = createRoot(document.getElementById('root')!);
const render = (options: Options) => act(async () => root.render(<Harness options={options} />));

const TWO = '第一句很長很長很長。第二句也是很長的一句話。';

// Renders part by part with progress, then saves once under a dated name.
{
  const synth = makeSynth();
  const saves: string[] = [];
  const saved: string[] = [];
  await render({
    synthesize: synth.synthesize,
    save: async (name, result) => {
      saves.push(`${name}|${result.srt.split('\n')[2]}`);
      return { wav: `/d/${name}.wav`, srt: `/d/${name}.srt` };
    },
    onSaved: (where) => saved.push(where.wav ?? ''),
  });
  let done: Promise<void> | undefined;
  await act(async () => {
    done = hook!.start('r1', TWO, 'codex');
  });
  await settle();
  assert.deepEqual(hook!.progress, { key: 'r1', done: 0, total: 2 });
  synth.pending[0].finish();
  await settle();
  assert.deepEqual(hook!.progress, { key: 'r1', done: 1, total: 2 });
  synth.pending[1].finish();
  await act(async () => await done);
  assert.equal(hook!.progress, null);
  assert.equal(saves.length, 1);
  assert.match(saves[0], /^OneBrain codex \d{4}-\d\d-\d\d \d{4}\|第一句很長很長很長。$/);
  assert.equal(saved.length, 1);
}

// Cancelling: the request is aborted, nothing is saved or reported.
{
  const synth = makeSynth();
  const events: string[] = [];
  await render({
    synthesize: synth.synthesize,
    save: async () => {
      events.push('saved');
      return { wav: null, srt: null };
    },
    onFailure: (reason) => events.push(reason),
  });
  let done: Promise<void> | undefined;
  await act(async () => {
    done = hook!.start('r2', TWO, 'codex');
  });
  await settle();
  await act(async () => hook!.cancel());
  assert.equal(synth.pending[0].signal.aborted, true);
  assert.equal(hook!.progress, null);
  synth.pending[0].finish();
  await act(async () => await done);
  assert.equal(synth.pending.length, 1, 'no further parts');
  assert.deepEqual(events, []);
}

// Cancelled after the audio is made but before saving: not saved.
{
  let release: () => void = () => undefined;
  const late = new Promise<ArrayBuffer>((resolve) => {
    release = () => resolve(wav(10).arrayBuffer() as unknown as ArrayBuffer);
  });
  const events: string[] = [];
  await render({
    synthesize: async () => ({ arrayBuffer: () => late }) as unknown as Blob,
    save: async () => {
      events.push('saved');
      return { wav: null, srt: null };
    },
    onSaved: () => events.push('reported'),
  });
  let done: Promise<void> | undefined;
  await act(async () => {
    done = hook!.start('r3', '只有一句很長很長。', 'x');
  });
  await settle();
  await act(async () => hook!.cancel());
  release();
  await act(async () => await done);
  assert.deepEqual(events, []);
}

// Starting another export drops the first; only the second is saved.
{
  const synth = makeSynth();
  const saved: string[] = [];
  await render({
    synthesize: synth.synthesize,
    save: async (name) => {
      saved.push(name);
      return { wav: null, srt: null };
    },
  });
  let first: Promise<void> | undefined;
  let second: Promise<void> | undefined;
  await act(async () => {
    first = hook!.start('a', '一句很長很長很長的話。', 'first');
  });
  await settle();
  await act(async () => {
    second = hook!.start('b', '另一句很長很長的話。', 'second');
  });
  await settle();
  assert.equal(synth.pending[0].signal.aborted, true);
  assert.equal((hook as Hook | null)!.progress?.key, 'b');
  synth.pending[0].finish();
  synth.pending[1].finish();
  await act(async () => {
    await first;
    await second;
  });
  assert.equal(saved.length, 1);
  assert.match(saved[0], /^OneBrain second /);
  assert.equal(hook!.progress, null);
}

// Failures are reported by kind.
{
  const reasons: string[] = [];
  const run = async (text: string, synthesize: Options['synthesize'], save?: Options['save']) => {
    await render({ synthesize, save, onFailure: (reason, detail) => reasons.push(`${reason}${detail ? `:${detail}` : ''}`) });
    await act(async () => hook!.start('k', text, 'x'));
    await settle();
  };
  await run('```\ncode only\n```', async () => wav(1));
  await run('一句。', async () => {
    throw new SpeechError('no-voice', 'none');
  });
  await run('一句。', async () => {
    throw new Error('Voicebox down');
  });
  await run('一句。', async () => wav(1), async () => {
    throw new Error('disk full');
  });
  assert.deepEqual(reasons, ['empty', 'no-voice', 'failed:Voicebox down', 'failed:disk full']);
  assert.equal(hook!.progress, null);
}

// Unmounting stops an export.
{
  const synth = makeSynth();
  await render({ synthesize: synth.synthesize });
  await act(async () => void hook!.start('u', TWO, 'x'));
  await settle();
  await act(async () => root.unmount());
  assert.equal(synth.pending[0].signal.aborted, true);
}

console.log('useSpeechExport tests passed');
process.exit(0);
