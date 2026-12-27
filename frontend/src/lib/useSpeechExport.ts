import { useCallback, useEffect, useRef, useState } from 'react';
import { loadSpeechSettings, SpeechError } from './speech';
import {
  exportName,
  NothingToExportError,
  renderSpeechExport,
  saveSpeechExport,
  type RenderOptions,
  type SavedExport,
  type SpeechExport,
} from './speechExport';

export interface SpeechExportProgress {
  key: string;
  done: number;
  total: number;
}

export type SpeechExportFailure = 'no-voice' | 'empty' | 'failed';

export interface UseSpeechExportOptions {
  onSaved?: (saved: SavedExport, result: SpeechExport, name: string) => void;
  onFailure?: (reason: SpeechExportFailure, detail?: string) => void;
  /** Seams for tests. */
  synthesize?: RenderOptions['synthesize'];
  save?: typeof saveSpeechExport;
}

/**
 * One export at a time: `start` renders and saves (dropping any export
 * still running); `cancel` or unmounting stops it and nothing is saved,
 * unless saving had already begun (then it is still reported).
 */
export const useSpeechExport = (options: UseSpeechExportOptions = {}) => {
  const [progress, setProgress] = useState<SpeechExportProgress | null>(null);
  const current = useRef<AbortController | null>(null);
  const optionsRef = useRef(options);
  optionsRef.current = options;

  const cancel = useCallback(() => {
    current.current?.abort();
    current.current = null;
    setProgress(null);
  }, []);

  useEffect(() => () => current.current?.abort(), []);

  const start = useCallback(
    async (key: string, markdown: string, label: string) => {
      cancel();
      const abort = new AbortController();
      current.current = abort;
      const mine = () => current.current === abort;
      setProgress({ key, done: 0, total: 0 });
      const { synthesize, save = saveSpeechExport, onSaved, onFailure } = optionsRef.current;
      try {
        const result = await renderSpeechExport(markdown, loadSpeechSettings(), {
          signal: abort.signal,
          synthesize,
          onProgress: (done, total) => mine() && setProgress({ key, done, total }),
        });
        if (!mine()) return;
        const name = exportName(label);
        const saved = await save(name, result);
        // Saved even if cancelled meanwhile: say so.
        onSaved?.(saved, result, name);
      } catch (error) {
        if (!mine()) return;
        if (error instanceof NothingToExportError) onFailure?.('empty');
        else if (error instanceof SpeechError && error.reason === 'no-voice') onFailure?.('no-voice');
        else onFailure?.('failed', error instanceof Error ? error.message : String(error));
      } finally {
        if (mine()) {
          current.current = null;
          setProgress(null);
        }
      }
    },
    [cancel],
  );

  return { progress, start, cancel };
};
