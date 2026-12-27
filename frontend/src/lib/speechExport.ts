/**
 * A reply or script rendered as one WAV with SRT subtitles, for voice-overs.
 *
 * The text is read the way read-aloud reads it (cleaned, pronunciation
 * dictionary applied, short sentences joined), one request per part; the
 * parts' audio is joined with a short pause between them. A long sentence
 * is cut by its spoken length and never inside a replaced word, each piece
 * keeping its written form. Subtitles show the text as written, one cue per
 * sentence (or piece), timed by each part's real length split by spoken
 * length. Speed is always 1.0x.
 *
 * Nothing here plays sound. On this Mac the files are saved side by side in
 * Downloads; on LAN access the browser downloads them.
 */
import { handleApiResponse, makeRequest } from './apiCore';
import { pronounce, type PronouncedSegment } from './pronunciation';
import {
  deviceScope,
  groupShort,
  isVoiceboxEngine,
  MAX_PART_CHARS,
  MIN_PART_CHARS,
  SOFT_BREAK,
  splitSentences,
  synthesizeSpeech,
  VOICEBOX_MIN_PART_CHARS,
  type SpeechSettings,
} from './speech';
import { speakableText } from './voicebox';

// ---------------------------------------------------------------------------
// Parts
// ---------------------------------------------------------------------------

export interface ExportPart {
  /** What is sent to the engine. */
  spoken: string;
  /** Its sentences (or pieces of a long one), as written and as said. */
  pieces: PronouncedSegment[];
}

const spokenSize = (text: string) => Array.from(text).length;

/**
 * A sentence cut into pieces of at most `max` spoken characters, after a
 * comma or space in the second half when there is one, never inside a
 * replaced word; each piece keeps what it says and how it is written.
 */
export const cutPieces = (segments: readonly PronouncedSegment[], max = MAX_PART_CHARS): PronouncedSegment[] => {
  const units = segments.flatMap((segment) =>
    segment.written === segment.spoken
      ? Array.from(segment.written, (c) => ({ written: c, spoken: c, size: 1, soft: SOFT_BREAK.test(c) }))
      : [{ ...segment, size: spokenSize(segment.spoken), soft: false }],
  );
  const pieces: PronouncedSegment[] = [];
  let start = 0;
  while (start < units.length) {
    let end = start;
    let size = 0;
    while (end < units.length && size + units[end].size <= max) {
      size += units[end].size;
      end += 1;
    }
    if (end === start) end += 1;
    else if (end < units.length) {
      for (let i = end - 1, upTo = size; i > start && upTo >= max / 2; upTo -= units[i].size, i -= 1) {
        if (units[i].soft) {
          end = i + 1;
          break;
        }
      }
    }
    const slice = units.slice(start, end);
    const piece = {
      written: slice.map((unit) => unit.written).join('').trim(),
      spoken: slice.map((unit) => unit.spoken).join('').trim(),
    };
    if (piece.spoken) pieces.push(piece);
    start = end;
  }
  return pieces;
};

export const exportParts = (
  markdown: string,
  settings: Pick<SpeechSettings, 'engine' | 'lexicon' | 'spellAcronyms'>,
): ExportPart[] => {
  // Whole sentences first: the dictionary sees every word complete.
  const pieces = splitSentences(speakableText(markdown, Infinity), true, Infinity).flatMap((sentence) =>
    cutPieces(pronounce(sentence, settings, true).segments),
  );
  const min = isVoiceboxEngine(settings.engine) ? VOICEBOX_MIN_PART_CHARS : MIN_PART_CHARS;
  return groupShort(pieces, true, min, (piece) => spokenSize(piece.spoken)).map((group) => ({
    pieces: group,
    spoken: group.map((piece) => piece.spoken).join(' '),
  }));
};

// ---------------------------------------------------------------------------
// WAV
// ---------------------------------------------------------------------------

export interface WavAudio {
  /** 1: integer PCM, 3: float. */
  format: number;
  channels: number;
  sampleRate: number;
  bitsPerSample: number;
  blockAlign: number;
  data: Uint8Array;
}

const tag = (bytes: Uint8Array, at: number) => String.fromCharCode(...bytes.subarray(at, at + 4));

/** The audio in a PCM or float WAV file. */
export const parseWav = (bytes: Uint8Array): WavAudio => {
  if (bytes.length < 12 || tag(bytes, 0) !== 'RIFF' || tag(bytes, 8) !== 'WAVE') {
    throw new Error('Not a WAV file');
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let fmt: Omit<WavAudio, 'data'> | null = null;
  let at = 12;
  while (at + 8 <= bytes.length) {
    const id = tag(bytes, at);
    const size = view.getUint32(at + 4, true);
    const body = at + 8;
    if (id === 'fmt ' && size >= 16) {
      let format = view.getUint16(body, true);
      // WAVE_FORMAT_EXTENSIBLE: the real format leads the sub-format GUID.
      if (format === 0xfffe && size >= 26) format = view.getUint16(body + 24, true);
      fmt = {
        format,
        channels: view.getUint16(body + 2, true),
        sampleRate: view.getUint32(body + 4, true),
        blockAlign: view.getUint16(body + 12, true),
        bitsPerSample: view.getUint16(body + 14, true),
      };
    } else if (id === 'data') {
      if (!fmt) throw new Error('WAV data before its format');
      if ((fmt.format !== 1 && fmt.format !== 3) || fmt.blockAlign === 0 || fmt.sampleRate === 0) {
        throw new Error('Unsupported WAV format');
      }
      // A streamed file may give a size past its end.
      const end = Math.min(bytes.length, body + size);
      const usable = end - body - ((end - body) % fmt.blockAlign);
      return { ...fmt, data: bytes.subarray(body, body + usable) };
    }
    at = body + size + (size % 2);
  }
  throw new Error('WAV without audio');
};

export const wavSeconds = (audio: WavAudio) => audio.data.length / audio.blockAlign / audio.sampleRate;

const sameFormat = (a: WavAudio, b: WavAudio) =>
  a.format === b.format &&
  a.channels === b.channels &&
  a.sampleRate === b.sampleRate &&
  a.bitsPerSample === b.bitsPerSample &&
  a.blockAlign === b.blockAlign;

/** One WAV of `parts` in order with `gap` seconds of silence between them. */
export const joinWavs = (parts: readonly WavAudio[], gap: number): { wav: Uint8Array; spans: [number, number][] } => {
  if (parts.length === 0) throw new Error('Nothing to join');
  const first = parts[0];
  if (!parts.every((part) => sameFormat(part, first))) throw new Error('The parts differ in audio format');
  const gapBytes = Math.round(gap * first.sampleRate) * first.blockAlign;
  const dataLength = parts.reduce((sum, part) => sum + part.data.length, 0) + gapBytes * (parts.length - 1);
  const wav = new Uint8Array(44 + dataLength);
  const view = new DataView(wav.buffer);
  const ascii = (at: number, text: string) => [...text].forEach((c, i) => (wav[at + i] = c.charCodeAt(0)));
  ascii(0, 'RIFF');
  view.setUint32(4, 36 + dataLength, true);
  ascii(8, 'WAVE');
  ascii(12, 'fmt ');
  view.setUint32(16, 16, true);
  view.setUint16(20, first.format, true);
  view.setUint16(22, first.channels, true);
  view.setUint32(24, first.sampleRate, true);
  view.setUint32(28, first.sampleRate * first.blockAlign, true);
  view.setUint16(32, first.blockAlign, true);
  view.setUint16(34, first.bitsPerSample, true);
  ascii(36, 'data');
  view.setUint32(40, dataLength, true);
  // Silence is 0, except for unsigned 8-bit samples.
  const silence = first.format === 1 && first.bitsPerSample === 8 ? 0x80 : 0;
  const spans: [number, number][] = [];
  let at = 44;
  parts.forEach((part, index) => {
    if (index > 0) {
      wav.fill(silence, at, at + gapBytes);
      at += gapBytes;
    }
    const start = (at - 44) / first.blockAlign / first.sampleRate;
    wav.set(part.data, at);
    at += part.data.length;
    spans.push([start, start + wavSeconds(part)]);
  });
  return { wav, spans };
};

// ---------------------------------------------------------------------------
// Subtitles
// ---------------------------------------------------------------------------

export interface Cue {
  start: number;
  end: number;
  text: string;
}

export const srtTime = (seconds: number) => {
  const ms = Math.max(0, Math.round(seconds * 1000));
  const pad = (value: number, size = 2) => String(value).padStart(size, '0');
  return `${pad(Math.floor(ms / 3_600_000))}:${pad(Math.floor(ms / 60_000) % 60)}:${pad(
    Math.floor(ms / 1000) % 60,
  )},${pad(ms % 1000, 3)}`;
};

export const buildSrt = (cues: readonly Cue[]) =>
  cues.map((cue, i) => `${i + 1}\n${srtTime(cue.start)} --> ${srtTime(cue.end)}\n${cue.text}\n`).join('\n');

/** A part's time split among its pieces by spoken length; cues show them as written. */
export const partCues = (pieces: readonly PronouncedSegment[], [start, end]: [number, number]): Cue[] => {
  const lengths = pieces.map((piece) => Math.max(1, spokenSize(piece.spoken)));
  const total = lengths.reduce((sum, length) => sum + length, 0);
  let at = start;
  return pieces.map((piece, i) => {
    const next = i === pieces.length - 1 ? end : at + ((end - start) * lengths[i]) / total;
    const cue = { start: at, end: next, text: piece.written };
    at = next;
    return cue;
  });
};

// ---------------------------------------------------------------------------
// Rendering and saving
// ---------------------------------------------------------------------------

/** The pause between parts. */
export const PART_GAP_SECONDS = 0.35;

export interface SpeechExport {
  wav: Blob;
  srt: string;
  seconds: number;
}

export interface RenderOptions {
  signal?: AbortSignal;
  /** Parts done so far and in all. */
  onProgress?: (done: number, total: number) => void;
  /** Seam for tests. */
  synthesize?: (text: string, signal: AbortSignal) => Promise<Blob>;
}

export class NothingToExportError extends Error {
  constructor() {
    super('Nothing to read in this text');
    this.name = 'NothingToExportError';
  }
}

const abortError = () => new DOMException('Export cancelled', 'AbortError');

export const renderSpeechExport = async (
  markdown: string,
  settings: SpeechSettings,
  options: RenderOptions = {},
): Promise<SpeechExport> => {
  const parts = exportParts(markdown, settings);
  if (parts.length === 0) throw new NothingToExportError();
  const signal = options.signal ?? new AbortController().signal;
  const synthesize = options.synthesize ?? ((text, abort) => synthesizeSpeech(text, settings, abort));
  const audio: WavAudio[] = [];
  options.onProgress?.(0, parts.length);
  for (const part of parts) {
    if (signal.aborted) throw abortError();
    const blob = await synthesize(part.spoken, signal);
    if (signal.aborted) throw abortError();
    audio.push(parseWav(new Uint8Array(await blob.arrayBuffer())));
    options.onProgress?.(audio.length, parts.length);
  }
  const { wav, spans } = joinWavs(audio, PART_GAP_SECONDS);
  const cues = parts.flatMap((part, i) => partCues(part.pieces, spans[i]));
  return {
    wav: new Blob([wav], { type: 'audio/wav' }),
    srt: buildSrt(cues),
    seconds: spans[spans.length - 1][1],
  };
};

/** A file name stem: what it is, then when, e.g. `OneBrain codex 2026-12-27 1850`. */
export const exportName = (label: string, now = new Date()) => {
  const pad = (value: number) => String(value).padStart(2, '0');
  const stamp = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())} ${pad(now.getHours())}${pad(
    now.getMinutes(),
  )}`;
  return `OneBrain ${label} ${stamp}`.replace(/[\\/:]/g, ' ').replace(/\s+/g, ' ').trim();
};

export interface SavedExport {
  /** Where the files are, when saved on this Mac; null when downloaded. */
  wav: string | null;
  srt: string | null;
}

const download = (blob: Blob, filename: string) => {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  link.rel = 'noopener';
  document.body.appendChild(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
};

export const saveSpeechExport = async (name: string, result: SpeechExport): Promise<SavedExport> => {
  if (deviceScope() !== 'desktop') {
    download(result.wav, `${name}.wav`);
    download(new Blob([result.srt], { type: 'application/x-subrip' }), `${name}.srt`);
    return { wav: null, srt: null };
  }
  const form = new FormData();
  form.append('name', name);
  form.append('wav', result.wav, `${name}.wav`);
  form.append('srt', result.srt);
  return handleApiResponse<SavedExport>(await makeRequest('/api/speech/export', { method: 'POST', body: form }));
};
