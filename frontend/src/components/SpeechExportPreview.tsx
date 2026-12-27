import { useCallback, useRef } from 'react';

/**
 * A player for an exported file. Muted means no sound from read-aloud at
 * all, previews included: while muted there is no player, and muting stops
 * one that is playing (its element is paused before it goes away). Saving
 * files works either way.
 */
export function SpeechExportPreview({ url, muted, mutedLabel }: { url: string; muted: boolean; mutedLabel: string }) {
  const audio = useRef<HTMLAudioElement | null>(null);
  const attach = useCallback((element: HTMLAudioElement | null) => {
    if (!element) audio.current?.pause();
    audio.current = element;
  }, []);
  if (muted) return <p className="settings-row-description">{mutedLabel}</p>;
  return <audio ref={attach} controls src={url} className="w-full" />;
}
