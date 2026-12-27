import { Volume2, VolumeX } from 'lucide-react';
import { updateSpeechSettings, useSpeechSettings } from '@/lib/speech';

/**
 * The always-there speaker switch for reading aloud. Muted is the default
 * and is remembered; muting stops what is playing at once (see useSpeech).
 */
export function SpeechMuteButton({
  t,
  className = '',
}: {
  t: (key: string) => string;
  className?: string;
}) {
  const { muted, auto } = useSpeechSettings();
  const label = t(muted ? 'speech.unmute' : 'speech.mute');
  const title = muted ? label : `${label} · ${t(auto ? 'speech.autoOn' : 'speech.manualOnly')}`;
  return (
    <button
      type="button"
      onClick={(event) => {
        event.stopPropagation();
        updateSpeechSettings({ muted: !muted });
      }}
      aria-pressed={!muted}
      aria-label={label}
      title={title}
      className={`p-1 rounded-full transition-colors cursor-pointer ${
        muted
          ? 'text-[var(--ink-tertiary)] hover:bg-[var(--surface-2)] hover:text-[var(--ink)]'
          : 'text-[var(--primary)] hover:bg-[var(--surface-2)]'
      } ${className}`}
    >
      {muted ? <VolumeX className="h-4 w-4" /> : <Volume2 className="h-4 w-4" />}
    </button>
  );
}
