import { useCallback, useEffect, useRef, useState } from 'react';
import { Loader2, Play, RefreshCw, Square } from 'lucide-react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { DropdownSelect } from './DropdownSelect';
import {
  loadVoiceboxSettings,
  resolveVoiceboxLanguage,
  saveVoiceboxSettings,
  voiceboxApi,
  type VoiceboxLanguage,
  type VoiceboxSettings as Settings,
  type VoiceboxStatus,
} from '@/lib/voicebox';

type Strings = Record<'en' | 'zh' | 'tw', string>;

const STRINGS = {
  title: { en: 'Voicebox', zh: 'Voicebox 语音', tw: 'Voicebox 語音' },
  intro: {
    en: 'Read agent replies aloud in a voice from Voicebox, the voice-cloning app on this Mac. Text goes only to Voicebox on this computer.',
    zh: '用本机 Voicebox（声音克隆 App）的声音朗读 agent 回复。文字只送到这台电脑上的 Voicebox。',
    tw: '用本機 Voicebox（聲音克隆 App）的聲音朗讀 agent 回覆。文字只送到這台電腦上的 Voicebox。',
  },
  connection: { en: 'Connection', zh: '连接状态', tw: '連線狀態' },
  checking: { en: 'Checking…', zh: '检查中…', tw: '檢查中…' },
  connected: { en: 'Connected', zh: '已连接', tw: '已連線' },
  notConnected: {
    en: 'Not reachable. Open Voicebox and check again.',
    zh: '连不上。请先打开 Voicebox 再重新检查。',
    tw: '連不上。請先開啟 Voicebox 再重新檢查。',
  },
  modelNotLoaded: {
    en: 'model not loaded yet; the first reading loads it',
    zh: '模型尚未加载，第一次朗读时会加载',
    tw: '模型尚未載入，第一次朗讀時會載入',
  },
  recheck: { en: 'Check again', zh: '重新检查', tw: '重新檢查' },
  enable: { en: 'Read-aloud button on replies', zh: '回复显示朗读按钮', tw: '回覆顯示朗讀按鈕' },
  enableDesc: {
    en: 'Adds a speaker button next to Copy on agent replies. Code blocks are skipped; at most 5000 characters are read.',
    zh: '在 agent 回复的「复制」旁加上喇叭按钮。会跳过程序代码区块，最多朗读 5000 字。',
    tw: '在 agent 回覆的「複製」旁加上喇叭按鈕。會跳過程式碼區塊，最多朗讀 5000 字。',
  },
  voice: { en: 'Voice', zh: '声音', tw: '聲音' },
  voiceDesc: {
    en: 'A voice profile made in Voicebox.',
    zh: '在 Voicebox 建立的声音档案。',
    tw: '在 Voicebox 建立的聲音檔案。',
  },
  noVoices: {
    en: 'No voices yet. Create one in Voicebox first.',
    zh: '还没有声音，请先在 Voicebox 建立。',
    tw: '還沒有聲音，請先在 Voicebox 建立。',
  },
  chooseVoice: { en: 'Choose a voice', zh: '选择声音', tw: '選擇聲音' },
  language: { en: 'Language', zh: '朗读语言', tw: '朗讀語言' },
  languageDesc: {
    en: 'Auto picks Chinese, Japanese, Korean or English from the text.',
    zh: '自动：依文字判断中文、日文、韩文或英文。',
    tw: '自動：依文字判斷中文、日文、韓文或英文。',
  },
  auto: { en: 'Auto', zh: '自动', tw: '自動' },
  test: { en: 'Test', zh: '试听', tw: '試聽' },
  testDesc: {
    en: 'Speak a short sentence with the chosen voice.',
    zh: '用选择的声音念一句话。',
    tw: '用選擇的聲音念一句話。',
  },
  sample: {
    en: 'Hello, this is OneBrain reading with Voicebox.',
    zh: '你好，这是 OneBrain 用 Voicebox 朗读的声音。',
    tw: '你好，這是 OneBrain 用 Voicebox 朗讀的聲音。',
  },
  stop: { en: 'Stop', zh: '停止', tw: '停止' },
  testFailed: { en: 'Could not play:', zh: '无法播放：', tw: '無法播放：' },
} satisfies Record<string, Strings>;

const LANGUAGE_LABELS: Record<Exclude<VoiceboxLanguage, 'auto'>, string> = {
  zh: '中文',
  en: 'English',
  ja: '日本語',
  ko: '한국어',
};

export function VoiceboxSettings() {
  const { locale } = useWorkspace();
  const key: keyof Strings = locale === 'zh-TW' ? 'tw' : locale === 'zh' ? 'zh' : 'en';
  const s = (name: keyof typeof STRINGS) => STRINGS[name][key];

  const [settings, setSettings] = useState<Settings>(loadVoiceboxSettings);
  const [status, setStatus] = useState<VoiceboxStatus | null>(null);
  const [checking, setChecking] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testError, setTestError] = useState<string | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const abortRef = useRef<AbortController | null>(null);

  const update = (patch: Partial<Settings>) => {
    // Read the saved copy, not state: two quick changes must not undo each other.
    const next = { ...loadVoiceboxSettings(), ...patch };
    saveVoiceboxSettings(next);
    setSettings(next);
  };

  const check = useCallback(async () => {
    setChecking(true);
    try {
      setStatus(await voiceboxApi.status());
    } catch (error) {
      setStatus({
        url: '',
        reachable: false,
        model_loaded: false,
        model_size: null,
        backend: null,
        profiles: [],
        error: error instanceof Error ? error.message : String(error),
      });
    } finally {
      setChecking(false);
    }
  }, []);

  useEffect(() => {
    void check();
  }, [check]);

  // Pick the only voice for the user, or drop a voice that no longer exists.
  useEffect(() => {
    if (!status?.reachable) return;
    const ids = status.profiles.map((profile) => profile.id);
    if (settings.profileId && ids.includes(settings.profileId)) return;
    const next = ids.length === 1 ? ids[0] : '';
    if (next !== settings.profileId) update({ profileId: next });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [status]);

  const stopTest = () => {
    abortRef.current?.abort();
    abortRef.current = null;
    audioRef.current?.pause();
    if (audioRef.current?.src) URL.revokeObjectURL(audioRef.current.src);
    audioRef.current = null;
    setTesting(false);
  };

  useEffect(() => stopTest, []);

  const test = async () => {
    if (testing) {
      stopTest();
      return;
    }
    const text = s('sample');
    const controller = new AbortController();
    abortRef.current = controller;
    setTesting(true);
    setTestError(null);
    try {
      const blob = await voiceboxApi.speak(
        {
          text,
          profile_id: settings.profileId,
          language: resolveVoiceboxLanguage(text, settings.language),
        },
        controller.signal,
      );
      if (controller.signal.aborted) return;
      const audio = new Audio(URL.createObjectURL(blob));
      audioRef.current = audio;
      audio.onended = stopTest;
      await audio.play();
    } catch (error) {
      if (controller.signal.aborted) return;
      setTestError(error instanceof Error ? error.message : String(error));
      stopTest();
    }
  };

  const toggleClass = (on: boolean) =>
    `relative h-6 w-11 shrink-0 rounded-full border transition-colors disabled:cursor-not-allowed disabled:opacity-60 ${
      on
        ? 'border-[var(--primary)] bg-[var(--primary)]'
        : 'border-[var(--hairline-strong)] bg-[var(--surface-3)]'
    }`;
  const buttonClass =
    'inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] px-3 text-[13px] text-[var(--ink)] transition hover:border-[var(--hairline-strong)] disabled:cursor-not-allowed disabled:opacity-50';

  const profiles = status?.profiles ?? [];
  const reachable = status?.reachable ?? false;
  const statusText = checking
    ? s('checking')
    : reachable
      ? [
          s('connected'),
          status?.model_size,
          status?.backend?.toUpperCase(),
          status?.model_loaded ? null : s('modelNotLoaded'),
        ]
          .filter(Boolean)
          .join(' · ')
      : s('notConnected');

  return (
    <div className="settings-content-panel space-y-4">
      <section className="space-y-2.5" aria-labelledby="voicebox-title">
        <h4 id="voicebox-title" className="settings-section-header">
          {s('title')}
        </h4>
        <p className="settings-row-description leading-snug">{s('intro')}</p>
        <div className="settings-list-group rounded-lg border">
          <div className="settings-preference-row flex items-center justify-between gap-4 border-b border-[var(--hairline)] px-4 py-3.5">
            <div className="min-w-0">
              <p className="settings-row-title">{s('connection')}</p>
              <p
                className={`settings-row-description mt-1 leading-snug ${
                  !checking && !reachable ? 'text-[var(--danger)]' : ''
                }`}
                role="status"
              >
                {statusText}
              </p>
              {!checking && !reachable && status?.error && (
                <p className="settings-row-description mt-1 break-all text-xs opacity-70">
                  {status.error}
                </p>
              )}
            </div>
            <button
              type="button"
              className={buttonClass}
              disabled={checking}
              onClick={() => void check()}
            >
              {checking ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <RefreshCw className="h-3.5 w-3.5" />
              )}
              {s('recheck')}
            </button>
          </div>

          <div className="settings-preference-row flex items-center justify-between gap-4 border-b border-[var(--hairline)] px-4 py-3.5">
            <div className="min-w-0">
              <p id="voicebox-enable-label" className="settings-row-title">
                {s('enable')}
              </p>
              <p className="settings-row-description mt-1 leading-snug">{s('enableDesc')}</p>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={settings.enabled}
              aria-labelledby="voicebox-enable-label"
              onClick={() => update({ enabled: !settings.enabled })}
              className={toggleClass(settings.enabled)}
            >
              <span
                className={`absolute left-0.5 top-0.5 h-[18px] w-[18px] rounded-full bg-white shadow-sm transition-transform ${
                  settings.enabled ? 'translate-x-5' : 'translate-x-0'
                }`}
              />
            </button>
          </div>

          <div className="settings-preference-row flex flex-col gap-3 border-b border-[var(--hairline)] px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between">
            <div className="min-w-0">
              <p className="settings-row-title">{s('voice')}</p>
              <p className="settings-row-description mt-1 leading-snug">
                {reachable && profiles.length === 0 ? s('noVoices') : s('voiceDesc')}
              </p>
            </div>
            <DropdownSelect
              value={settings.profileId}
              options={profiles.map((profile) => ({
                id: profile.id,
                label: profile.name,
                hint: profile.language ?? undefined,
              }))}
              showSearch={false}
              disabled={!reachable || profiles.length === 0}
              placeholder={s('chooseVoice')}
              onChange={(value) => update({ profileId: value })}
              className="w-full shrink-0 sm:w-[200px]"
            />
          </div>

          <div className="settings-preference-row flex flex-col gap-3 border-b border-[var(--hairline)] px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between">
            <div className="min-w-0">
              <p className="settings-row-title">{s('language')}</p>
              <p className="settings-row-description mt-1 leading-snug">{s('languageDesc')}</p>
            </div>
            <DropdownSelect
              value={settings.language}
              options={[
                { id: 'auto', label: s('auto') },
                ...Object.entries(LANGUAGE_LABELS).map(([id, label]) => ({ id, label })),
              ]}
              showSearch={false}
              placeholder={s('language')}
              onChange={(value) => update({ language: value as VoiceboxLanguage })}
              className="w-full shrink-0 sm:w-[200px]"
            />
          </div>

          <div className="settings-preference-row flex items-center justify-between gap-4 px-4 py-3.5">
            <div className="min-w-0">
              <p className="settings-row-title">{s('test')}</p>
              <p className="settings-row-description mt-1 leading-snug">{s('testDesc')}</p>
              {testError && (
                <p role="alert" className="mt-1 break-all text-xs text-[var(--danger)]">
                  {s('testFailed')} {testError}
                </p>
              )}
            </div>
            <button
              type="button"
              className={buttonClass}
              disabled={!reachable || !settings.profileId}
              onClick={() => void test()}
            >
              {testing ? <Square className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
              {testing ? s('stop') : s('test')}
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}
