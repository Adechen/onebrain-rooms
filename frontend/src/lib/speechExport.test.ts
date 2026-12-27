// Run with: pnpm exec tsx src/lib/speechExport.test.ts
// Nothing here plays sound or writes files: synthesis, saving and fetch are fakes.
import assert from 'node:assert/strict';
import {
  DEFAULT_SPEECH_SETTINGS,
  MAX_PART_CHARS,
  SpeechError,
  VOICEBOX_MIN_PART_CHARS,
  type SpeechSettings,
} from './speech';
import {
  buildSrt,
  exportName,
  cutPieces,
  exportParts,
  type ExportPart,
  joinWavs,
  NothingToExportError,
  parseWav,
  partCues,
  PART_GAP_SECONDS,
  renderSpeechExport,
  saveSpeechExport,
  srtTime,
  wavSeconds,
  type WavAudio,
} from './speechExport';

/** A WAV file: `extra` chunks go before `data`. */
const makeWav = (
  samples: number[],
  { rate = 1000, bits = 16, format = 1, extensible = false, extra = [] as Uint8Array[], declared }: {
    rate?: number;
    bits?: number;
    format?: number;
    extensible?: boolean;
    extra?: Uint8Array[];
    declared?: number;
  } = {},
) => {
  const block = bits / 8;
  const data = new Uint8Array(samples.length * block);
  const dataView = new DataView(data.buffer);
  samples.forEach((sample, i) => {
    if (bits === 16) dataView.setInt16(i * 2, sample, true);
    else if (bits === 32) dataView.setFloat32(i * 4, sample, true);
    else data[i] = sample;
  });
  const fmtSize = extensible ? 40 : 16;
  const fmt = new Uint8Array(8 + fmtSize);
  const f = new DataView(fmt.buffer);
  fmt.set([...'fmt '].map((c) => c.charCodeAt(0)), 0);
  f.setUint32(4, fmtSize, true);
  f.setUint16(8, extensible ? 0xfffe : format, true);
  f.setUint16(10, 1, true);
  f.setUint32(12, rate, true);
  f.setUint32(16, rate * block, true);
  f.setUint16(20, block, true);
  f.setUint16(22, bits, true);
  if (extensible) f.setUint16(8 + 24, format, true);
  const head = new Uint8Array(8);
  head.set([...'data'].map((c) => c.charCodeAt(0)), 0);
  new DataView(head.buffer).setUint32(4, declared ?? data.length, true);
  const body = [fmt, ...extra, head, data];
  const size = body.reduce((sum, part) => sum + part.length, 0);
  const wav = new Uint8Array(12 + size);
  wav.set([...'RIFFxxxxWAVE'].map((c) => c.charCodeAt(0)), 0);
  new DataView(wav.buffer).setUint32(4, 4 + size, true);
  let at = 12;
  for (const part of body) {
    wav.set(part, at);
    at += part.length;
  }
  return wav;
};
const chunk = (id: string, size: number) => {
  const bytes = new Uint8Array(8 + size + (size % 2));
  bytes.set([...id].map((c) => c.charCodeAt(0)), 0);
  new DataView(bytes.buffer).setUint32(4, size, true);
  return bytes;
};
const samplesOf = (audio: WavAudio) =>
  Array.from({ length: audio.data.length / 2 }, (_, i) =>
    new DataView(audio.data.buffer, audio.data.byteOffset).getInt16(i * 2, true),
  );

// Reading WAV files: macOS (16-bit), Voicebox (float, extensible), extra
// chunks of odd size, a size past the end, and what is not audio.
{
  const plain = parseWav(makeWav([1, -2, 3]));
  assert.deepEqual(
    { format: plain.format, channels: plain.channels, rate: plain.sampleRate, bits: plain.bitsPerSample },
    { format: 1, channels: 1, rate: 1000, bits: 16 },
  );
  assert.deepEqual(samplesOf(plain), [1, -2, 3]);
  assert.equal(wavSeconds(plain), 0.003);
  const float = parseWav(makeWav([0.5, -0.5], { bits: 32, format: 3, extensible: true }));
  assert.equal(float.format, 3);
  assert.equal(float.data.length, 8);
  assert.deepEqual(samplesOf(parseWav(makeWav([7, 8], { extra: [chunk('LIST', 3)] }))), [7, 8], 'odd chunk padded');
  assert.deepEqual(samplesOf(parseWav(makeWav([7, 8], { declared: 0xffffffff }))), [7, 8], 'size past the end');
  assert.equal(parseWav(makeWav([7, 8]).subarray(0, -1)).data.length, 2, 'whole samples only');
  assert.throws(() => parseWav(new TextEncoder().encode('RIFF....AVI LIST')), /Not a WAV/);
  assert.throws(() => parseWav(makeWav([1], { format: 2 })), /Unsupported/);
  const noData = makeWav([]).subarray(0, 12 + 24);
  assert.throws(() => parseWav(noData), /without audio/);
}

// Joining: one header, parts in order with silence between, their times.
{
  const a = parseWav(makeWav([1, 2, 3, 4]));
  const b = parseWav(makeWav([5, 6]));
  const { wav, spans } = joinWavs([a, b], 0.002);
  const joined = parseWav(wav);
  assert.deepEqual(samplesOf(joined), [1, 2, 3, 4, 0, 0, 5, 6]);
  assert.equal(new DataView(wav.buffer).getUint32(4, true), wav.length - 8, 'RIFF size');
  assert.equal(new DataView(wav.buffer).getUint32(28, true), 2000, 'byte rate');
  assert.deepEqual(spans, [
    [0, 0.004],
    [0.006, 0.008],
  ]);
  const eight = joinWavs([parseWav(makeWav([1], { bits: 8 })), parseWav(makeWav([2], { bits: 8 }))], 0.001);
  assert.deepEqual([...parseWav(eight.wav).data], [1, 0x80, 2], 'unsigned 8-bit silence');
  assert.throws(() => joinWavs([a, parseWav(makeWav([1], { rate: 2000 }))], 0), /differ/);
  assert.throws(() => joinWavs([], 0), /Nothing/);
}

// Subtitles.
assert.equal(srtTime(0), '00:00:00,000');
assert.equal(srtTime(3725.0456), '01:02:05,046');
assert.equal(srtTime(-1), '00:00:00,000');
// Timed by spoken length, shown as written.
assert.deepEqual(
  partCues(
    [
      { written: 'LDO。', spoken: 'L D O。' },
      { written: '三四五六七八', spoken: '三四五六七八' },
    ],
    [1, 4],
  ),
  [
    { start: 1, end: 2.5, text: 'LDO。' },
    { start: 2.5, end: 4, text: '三四五六七八' },
  ],
);
assert.equal(
  buildSrt([
    { start: 0, end: 1.5, text: '第一句。' },
    { start: 1.85, end: 3, text: '第二句。' },
  ]),
  '1\n00:00:00,000 --> 00:00:01,500\n第一句。\n\n2\n00:00:01,850 --> 00:00:03,000\n第二句。\n',
);

// Parts: read as read-aloud reads them, subtitles as written.
const settings: SpeechSettings = { ...DEFAULT_SPEECH_SETTINGS, engine: 'macos' };
{
  const parts = exportParts('## 標題\n\n主控用 STM32。接上 LDO。好。\n\n```\ncode\n```\n| a | b |', settings);
  const written = (part: ExportPart) => part.pieces.map((piece) => piece.written);
  assert.deepEqual(
    parts.map((part) => part.spoken),
    ['標題', '主控用 S T M 三十二。 接上 L D O。', '好。'],
  );
  assert.deepEqual(parts.map(written), [['標題'], ['主控用 STM32。', '接上 LDO。'], ['好。']]);
  const voicebox = exportParts('第一句。短。短。短。', { ...settings, engine: 'voicebox-0.6B' });
  assert.deepEqual(voicebox.map(written), [['第一句。'], ['短。', '短。', '短。']]);
  assert.deepEqual(exportParts('```\nonly code\n```', settings), []);
}

// A long sentence is cut by what is said, never inside a replaced word, and
// every piece keeps its written form for the subtitles.
{
  const lead = '甲'.repeat(198);
  const chip = { ...settings, lexicon: [{ term: 'STM32', say: '晶片' }] };
  const parts = exportParts(`${lead}STM32。`, chip);
  const pieces = parts.flatMap((part) => part.pieces);
  assert.equal(pieces.map((piece) => piece.spoken).join(''), `${lead}晶片。`, 'the dictionary applies across the cut');
  assert.equal(pieces.map((piece) => piece.written).join(''), `${lead}STM32。`);
  assert.ok(pieces.every((piece) => !/S\s*T$|^M32/.test(piece.spoken)));
  const spelled = exportParts(`${lead}STM32。`, settings).flatMap((part) => part.pieces);
  assert.equal(spelled.map((piece) => piece.spoken).join(''), `${lead}S T M 三十二。`);
  assert.ok(spelled.some((piece) => piece.written.endsWith('STM32。') && piece.spoken.endsWith('S T M 三十二。')));
  // A spoken form much longer than the term: requests stay within one part,
  // far under the server's limit, and the subtitles keep the term.
  const long = { ...settings, lexicon: [{ term: '甲', say: '乙'.repeat(80) }], spellAcronyms: false };
  const longParts = exportParts(`${'甲 '.repeat(100)}。`, long);
  assert.ok(longParts.length > 1);
  for (const part of longParts) {
    assert.ok(Array.from(part.spoken).length <= MAX_PART_CHARS + VOICEBOX_MIN_PART_CHARS, `${part.spoken.length}`);
    for (const piece of part.pieces) assert.ok(Array.from(piece.spoken).length <= MAX_PART_CHARS);
  }
  assert.equal(
    longParts.flatMap((part) => part.pieces).map((piece) => piece.written).join(' '),
    `${'甲 '.repeat(100)}。`,
  );
  const noSpace = exportParts('甲'.repeat(100), long).flatMap((part) => part.pieces);
  assert.ok(noSpace.every((piece) => Array.from(piece.spoken).length <= MAX_PART_CHARS));
  assert.equal(noSpace.map((piece) => piece.written).join(''), '甲'.repeat(100));
  assert.equal(noSpace.map((piece) => piece.spoken).join(''), '乙'.repeat(8000));
}

// Cutting: after a comma or space in the second half when there is one.
assert.deepEqual(
  cutPieces([{ written: '一二三    ', spoken: '一二三    ' }], 3),
  [{ written: '一二三', spoken: '一二三' }],
  'no empty piece (and so no empty request) from trailing spaces',
);
assert.deepEqual(
  cutPieces([{ written: '一二三，四五六七八', spoken: '一二三，四五六七八' }], 6).map((piece) => piece.spoken),
  ['一二三，', '四五六七八'],
);
assert.deepEqual(
  cutPieces([{ written: '一，二三四五六七八', spoken: '一，二三四五六七八' }], 6).map((piece) => piece.spoken),
  ['一，二三四五', '六七八'],
  'a break in the first half is not used',
);
assert.deepEqual(
  cutPieces(
    [
      { written: '一二', spoken: '一二' },
      { written: 'AB', spoken: 'A B C D' },
    ],
    6,
  ),
  [
    { written: '一二', spoken: '一二' },
    { written: 'AB', spoken: 'A B C D' },
  ],
  'a replaced word moves whole to the next piece',
);

// Rendering: one request per part, in order, with progress; the subtitles
// follow the real audio length.
const wavBlob = (samples: number) => new Blob([makeWav(Array.from({ length: samples }, () => 1), { rate: 100 })]);
{
  const asked: string[] = [];
  const progress: string[] = [];
  const result = await renderSpeechExport('第一句很長很長。第二句也是很長的一句話了。', settings, {
    synthesize: async (text) => {
      asked.push(text);
      return wavBlob(asked.length === 1 ? 100 : 200);
    },
    onProgress: (done, total) => progress.push(`${done}/${total}`),
  });
  assert.deepEqual(asked, ['第一句很長很長。', '第二句也是很長的一句話了。']);
  assert.deepEqual(progress, ['0/2', '1/2', '2/2']);
  assert.equal(result.seconds, 3 + PART_GAP_SECONDS);
  assert.equal(
    result.srt,
    '1\n00:00:00,000 --> 00:00:01,000\n第一句很長很長。\n\n2\n00:00:01,350 --> 00:00:03,350\n第二句也是很長的一句話了。\n',
  );
  const audio = parseWav(new Uint8Array(await result.wav.arrayBuffer()));
  assert.equal(audio.data.length, (100 + 35 + 200) * 2);
  assert.equal(result.wav.type, 'audio/wav');
}
// Nothing to read, no voice, cancelling: stops at once, nothing more asked.
await assert.rejects(renderSpeechExport('```\nx\n```', settings, { synthesize: async () => wavBlob(1) }), NothingToExportError);
await assert.rejects(
  renderSpeechExport('一句。', settings, {
    synthesize: async () => {
      throw new SpeechError('no-voice', 'none');
    },
  }),
  (error: unknown) => error instanceof SpeechError && error.reason === 'no-voice',
);
{
  const abort = new AbortController();
  let asked = 0;
  await assert.rejects(
    renderSpeechExport('第一句很長很長。第二句也是很長的一句話了。第三句也一樣長長長長。', settings, {
      signal: abort.signal,
      synthesize: async (_text, signal) => {
        asked += 1;
        assert.equal(signal, abort.signal);
        abort.abort();
        return wavBlob(1);
      },
    }),
    /cancelled/,
  );
  assert.equal(asked, 1);
}

// Cancelled while the last part arrives: nothing is returned.
{
  const abort = new AbortController();
  await assert.rejects(
    renderSpeechExport('只有一句。', settings, {
      signal: abort.signal,
      synthesize: async () => {
        abort.abort();
        return wavBlob(1);
      },
    }),
    /cancelled/,
  );
}

// File names.
assert.equal(exportName('codex', new Date(2026, 11, 27, 9, 5)), 'OneBrain codex 2026-12-27 0905');
assert.equal(exportName('a/b: c', new Date(2026, 0, 2, 13, 40)), 'OneBrain a b c 2026-01-02 1340');

// Saving: on this Mac, sent to the server once with both files; on LAN
// access, two browser downloads and nothing sent.
{
  const { JSDOM } = await import('jsdom');
  const dom = new JSDOM('<!doctype html><body></body>', { url: 'http://127.0.0.1:23751' });
  const sent: { url: string; init: RequestInit }[] = [];
  const clicked: string[] = [];
  Object.assign(globalThis, { window: dom.window, document: dom.window.document });
  globalThis.fetch = (async (url: string, init: RequestInit) => {
    sent.push({ url, init });
    return new Response(JSON.stringify({ success: true, data: { wav: '/Users/x/Downloads/t.wav', srt: '/Users/x/Downloads/t.srt' } }), {
      headers: { 'Content-Type': 'application/json' },
    });
  }) as typeof fetch;
  const result = { wav: new Blob([makeWav([1])], { type: 'audio/wav' }), srt: '1\n', seconds: 1 };
  (dom.window as unknown as Record<string, unknown>).__TAURI__ = {};
  const saved = await saveSpeechExport('t', result);
  assert.deepEqual(saved, { wav: '/Users/x/Downloads/t.wav', srt: '/Users/x/Downloads/t.srt' });
  assert.equal(sent.length, 1);
  assert.equal(sent[0].url, '/api/speech/export');
  const form = sent[0].init.body as FormData;
  assert.equal(form.get('name'), 't');
  assert.equal(form.get('srt'), '1\n');
  assert.ok(form.get('wav') instanceof Blob);
  assert.equal(new Headers(sent[0].init.headers).get('Content-Type'), null, 'the browser sets the multipart type');

  delete (dom.window as unknown as Record<string, unknown>).__TAURI__;
  dom.window.HTMLAnchorElement.prototype.click = function (this: HTMLAnchorElement) {
    clicked.push(this.download);
  };
  Object.assign(globalThis.URL, { createObjectURL: () => 'blob:x', revokeObjectURL: () => undefined });
  const downloaded = await saveSpeechExport('t', result);
  assert.deepEqual(downloaded, { wav: null, srt: null });
  assert.deepEqual(clicked, ['t.wav', 't.srt']);
  assert.equal(sent.length, 1, 'nothing sent from LAN access');
}

console.log('speechExport tests passed');
process.exit(0);
