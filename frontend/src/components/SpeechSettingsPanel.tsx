import { useCallback, useEffect, useMemo, useState } from 'react';
import { FileAudio, FolderOpen, Loader2, Play, Plus, RefreshCw, RotateCcw, Square, Trash2 } from 'lucide-react';
import { useWorkspace } from '@/context/WorkspaceContext';
import { DropdownSelect, type DropdownSelectOption } from './DropdownSelect';
import {
  DEFAULT_MACOS_VOICE,
  SPEECH_RATES,
  SYSTEM_MACOS_VOICE,
  isVoiceboxEngine,
  macosSpeechApi,
  updateSpeechSettings,
  useSpeechSettings,
  type MacVoices,
  type SpeechEngine,
  type SpeechSettings,
} from '@/lib/speech';
import {
  DEFAULT_LEXICON,
  MAX_LEXICON_ENTRIES,
  MAX_SAY_CHARS,
  MAX_TERM_CHARS,
  type PronunciationEntry,
} from '@/lib/pronunciation';
import { useSpeechTest } from '@/lib/useSpeech';
import { useSpeechExport } from '@/lib/useSpeechExport';
import type { SpeechExport } from '@/lib/speechExport';
import { openInSystemFileManager } from '@/lib/systemFileManager';
import { SpeechExportPreview } from './SpeechExportPreview';
import { voiceboxApi, type VoiceboxLanguage, type VoiceboxStatus } from '@/lib/voicebox';

type Strings = Record<'en' | 'zh' | 'tw', string>;

const STRINGS = {
  title: { en: 'Read aloud', zh: '语音朗读', tw: '語音朗讀' },
  intro: {
    en: 'Hear agent replies. The audio is made on this computer and plays on the device you are using; it never goes to another service.',
    zh: '把 agent 回复念出来。声音在这台电脑上生成，在你正在操作的设备上播放，不会送到其他服务。',
    tw: '把 agent 回覆念出來。聲音在這台電腦上生成，在你正在操作的裝置上播放，不會送到其他服務。',
  },
  sound: { en: 'Sound', zh: '声音开关', tw: '聲音開關' },
  soundDesc: {
    en: 'Off (muted) by default. When muted nothing is read aloud or played, previews included. Saving audio files still works (silently). The speaker button next to the message box does the same.',
    zh: '默认关闭（静音）。静音时不朗读、不播放任何声音，试听与预览也一样；存成音频仍可使用（不会出声）。输入框旁的喇叭按钮也能切换。',
    tw: '預設關閉（靜音）。靜音時不朗讀、不播放任何聲音，試聽與預覽也一樣；存成音檔仍可使用（不會出聲）。輸入框旁的喇叭按鈕也能切換。',
  },
  launchMute: { en: 'Muted when the app opens', zh: '每次打开 app 都先静音', tw: '每次開啟 app 都先靜音' },
  launchMuteDesc: {
    en: 'Sound left on stays off next time until you turn it on, so the app never starts talking at the office.',
    zh: '就算上次开着声音，下次打开也会先静音，要用时再按喇叭开启，避免在公司一打开就出声。',
    tw: '就算上次開著聲音，下次開啟也會先靜音，要用時再按喇叭開啟，避免在公司一打開就出聲。',
  },
  manual: { en: 'Read-aloud button on replies', zh: '回复显示朗读按钮', tw: '回覆顯示朗讀按鈕' },
  manualDesc: {
    en: 'A speaker button next to Copy reads that reply. Code blocks are skipped.',
    zh: '「复制」旁的喇叭按钮会朗读该则回复。跳过程序代码区块。',
    tw: '「複製」旁的喇叭按鈕會朗讀該則回覆。跳過程式碼區塊。',
  },
  auto: { en: 'Read new replies automatically', zh: '自动朗读新回复', tw: '自動朗讀新回覆' },
  autoDesc: {
    en: 'Only new replies in the open chat, one after another. Reading starts at the first sentence; Voicebox then reads a sentence or two at a time.',
    zh: '只念目前对话的新回复，依序播放。从第一句就开始念；Voicebox 之后每次念一两句。',
    tw: '只念目前對話的新回覆，依序播放。從第一句就開始念；Voicebox 之後每次念一兩句。',
  },
  onlyToMe: { en: 'Only what is sent to me', zh: '只念给我的消息', tw: '只念給我的訊息' },
  onlyToMeDesc: {
    en: 'Auto-read skips what members send each other (reviews, handoffs). The button on each reply still reads anything.',
    zh: '自动朗读略过成员之间互传的消息（审查、交接）。每则回复上的朗读按钮仍可念任何消息。',
    tw: '自動朗讀略過成員之間互傳的訊息（審查、交接）。每則回覆上的朗讀按鈕仍可念任何訊息。',
  },
  rate: { en: 'Speed', zh: '语速', tw: '語速' },
  rateDesc: {
    en: 'Applies at once, also to what is playing. Tables, code, web addresses and paths are never read in full.',
    zh: '立即生效，包括正在播放的。表格、代码、网址和路径不会整段照念。',
    tw: '立即生效，包括正在播放的。表格、程式碼、網址和路徑不會整段照念。',
  },
  engine: { en: 'Engine', zh: '语音引擎', tw: '語音引擎' },
  engineDesc: {
    en: 'macOS speech is instant; Voicebox speaks in your cloned voice but takes seconds.',
    zh: 'macOS 语音几乎即时；Voicebox 用你的克隆声音，但要几秒钟。',
    tw: 'macOS 語音幾乎即時；Voicebox 用你的克隆聲音，但要幾秒鐘。',
  },
  engineMac: { en: 'macOS speech', zh: 'macOS 内置语音', tw: 'macOS 內建語音' },
  engineVb06: { en: 'Voicebox 0.6B (faster)', zh: 'Voicebox 0.6B（较快）', tw: 'Voicebox 0.6B（較快）' },
  engineVb17: { en: 'Voicebox 1.7B (better)', zh: 'Voicebox 1.7B（音质较好）', tw: 'Voicebox 1.7B（音質較好）' },
  macVoice: { en: 'macOS voice', zh: 'macOS 声音', tw: 'macOS 聲音' },
  macVoiceDesc: {
    en: 'Voices installed on this Mac. Meijia is Taiwanese Mandarin.',
    zh: '这台 Mac 已安装的声音。美佳（Meijia）是台湾中文。',
    tw: '這台 Mac 已安裝的聲音。美佳（Meijia）是台灣中文。',
  },
  systemVoice: {
    en: 'System voice (incl. Siri)',
    zh: '系统声音（可用 Siri）',
    tw: '系統聲音（可用 Siri）',
  },
  systemVoiceHint: {
    en: 'Set in System Settings > Accessibility > Spoken Content',
    zh: '在 系统设置 > 辅助功能 > 朗读内容 选择',
    tw: '在 系統設定 > 輔助使用 > 朗讀內容 選擇',
  },
  macUnavailable: {
    en: 'macOS speech is not available on this server.',
    zh: '这台服务器没有 macOS 语音。',
    tw: '這台伺服器沒有 macOS 語音。',
  },
  connection: { en: 'Voicebox connection', zh: 'Voicebox 连接', tw: 'Voicebox 連線' },
  checking: { en: 'Checking…', zh: '检查中…', tw: '檢查中…' },
  connected: { en: 'Connected', zh: '已连接', tw: '已連線' },
  notConnected: {
    en: 'Not reachable. Open Voicebox and check again.',
    zh: '连不上。请先打开 Voicebox 再重新检查。',
    tw: '連不上。請先開啟 Voicebox 再重新檢查。',
  },
  loadedModel: { en: 'loaded', zh: '已加载', tw: '已載入' },
  recheck: { en: 'Check again', zh: '重新检查', tw: '重新檢查' },
  voice: { en: 'Voicebox voice', zh: 'Voicebox 声音', tw: 'Voicebox 聲音' },
  voiceDesc: { en: 'A voice profile made in Voicebox.', zh: '在 Voicebox 建立的声音档案。', tw: '在 Voicebox 建立的聲音檔案。' },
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
  autoLang: { en: 'Auto', zh: '自动', tw: '自動' },
  test: { en: 'Test', zh: '试听', tw: '試聽' },
  testDesc: {
    en: 'Speak a short sentence with these settings.',
    zh: '用目前设置念一句话。',
    tw: '用目前設定念一句話。',
  },
  testMuted: {
    en: 'Sound is off. Turn it on above to test.',
    zh: '目前静音，请先在上方开启声音再试听。',
    tw: '目前靜音，請先在上方開啟聲音再試聽。',
  },
  sample: {
    en: 'Hello, this is OneBrain reading aloud.',
    zh: '你好，这是 OneBrain 的语音朗读。',
    tw: '你好，這是 OneBrain 的語音朗讀。',
  },
  stop: { en: 'Stop', zh: '停止', tw: '停止' },
  testFailed: { en: 'Could not play:', zh: '无法播放：', tw: '無法播放：' },
  lexicon: { en: 'Pronunciation', zh: '发音字典', tw: '發音字典' },
  lexiconDesc: {
    en: 'How terms are said, for every engine. A term is matched as written (case included) and only as a whole word: STM32 does not change STM32F4, so give that its own entry.',
    zh: '设置术语怎么念，所有引擎通用。依写法比对（大小写须相同），且只比对完整的词：STM32 不会改到 STM32F4，需要的话另外新增一笔。',
    tw: '設定術語怎麼念，所有引擎通用。依寫法比對（大小寫須相同），且只比對完整的詞：STM32 不會改到 STM32F4，需要的話另外新增一筆。',
  },
  spellAcronyms: { en: 'Spell out acronyms', zh: '缩写逐字母念', tw: '縮寫逐字母念' },
  spellAcronymsDesc: {
    en: 'All-capital words of 2 to 5 letters (LDO, UART, PCB) are said letter by letter. Entries below take priority.',
    zh: '2 到 5 个大写字母的词（LDO、UART、PCB）逐字母念。下方字典优先。',
    tw: '2 到 5 個大寫字母的詞（LDO、UART、PCB）逐字母念。下方字典優先。',
  },
  term: { en: 'Written', zh: '写法', tw: '寫法' },
  say: { en: 'Said as', zh: '念成', tw: '念成' },
  addTerm: { en: 'Add', zh: '新增', tw: '新增' },
  resetLexicon: { en: 'Restore defaults', zh: '恢复默认', tw: '恢復預設' },
  removeTerm: { en: 'Remove', zh: '删除', tw: '刪除' },
  noTerms: { en: 'No entries.', zh: '没有条目。', tw: '沒有條目。' },
  script: { en: 'Save a script as audio', zh: '讲稿存成音频', tw: '講稿存成音檔' },
  scriptDesc: {
    en: 'Paste a talk or voice-over script: it is read with the engine, voice and pronunciation above and saved as one WAV with SRT subtitles (on this Mac, in Downloads). Always at 1.0x. Works while muted; the preview plays only with sound on.',
    zh: '贴上演讲稿或配音稿，用上方的引擎、声音和发音字典念成一个 WAV，并附 SRT 字幕（在这台 Mac 上存到「下载」）。固定 1.0x 语速。静音时也能存档，开启声音才能预览。',
    tw: '貼上演講稿或配音稿，用上方的引擎、聲音和發音字典念成一個 WAV，並附 SRT 字幕（在這台 Mac 上存到「下載」）。固定 1.0x 語速。靜音時也能存檔，開啟聲音才能預覽。',
  },
  scriptPlaceholder: { en: 'Script text…', zh: '讲稿内容…', tw: '講稿內容…' },
  scriptSave: { en: 'Save audio', zh: '存成音频', tw: '存成音檔' },
  previewMuted: {
    en: 'Sound is off: turn it on above to preview.',
    zh: '目前静音：在上方开启声音即可预览。',
    tw: '目前靜音：在上方開啟聲音即可預覽。',
  },
  scriptCancel: { en: 'Cancel', zh: '取消', tw: '取消' },
  scriptProgress: { en: 'Generating', zh: '生成中', tw: '生成中' },
  scriptSaved: { en: 'Saved:', zh: '已存：', tw: '已存：' },
  scriptDownloaded: { en: 'Downloaded:', zh: '已下载：', tw: '已下載：' },
  scriptReveal: { en: 'Show in Finder', zh: '在 Finder 中显示', tw: '在 Finder 中顯示' },
  scriptEmpty: { en: 'Nothing to read in this text.', zh: '这段文字没有可朗读的内容。', tw: '這段文字沒有可朗讀的內容。' },
  scriptFailed: { en: 'Could not save:', zh: '无法存档：', tw: '無法存檔：' },
  scriptUnavailable: {
    en: 'Choose a working engine and voice above first.',
    zh: '请先在上方选好可用的引擎和声音。',
    tw: '請先在上方選好可用的引擎和聲音。',
  },
} satisfies Record<string, Strings>;

const LANGUAGE_LABELS: Record<Exclude<VoiceboxLanguage, 'auto'>, string> = {
  zh: '中文',
  en: 'English',
  ja: '日本語',
  ko: '한국어',
};

/** Taiwanese voices first, then other Chinese, then the rest. */
const voiceRank = (locale: string) =>
  locale === 'zh_TW' ? 0 : locale.startsWith('zh') ? 1 : locale.startsWith('en') ? 2 : 3;

export function SpeechSettingsPanel() {
  const { locale } = useWorkspace();
  const key: keyof Strings = locale === 'zh-TW' ? 'tw' : locale === 'zh' ? 'zh' : 'en';
  const s = (name: keyof typeof STRINGS) => STRINGS[name][key];

  const settings = useSpeechSettings();
  const update = (patch: Partial<SpeechSettings>) => updateSpeechSettings(patch);
  const voicebox = isVoiceboxEngine(settings.engine);

  const [macVoices, setMacVoices] = useState<MacVoices | null>(null);
  const [status, setStatus] = useState<VoiceboxStatus | null>(null);
  const [checking, setChecking] = useState(false);

  useEffect(() => {
    let alive = true;
    macosSpeechApi
      .voices()
      .then((voices) => alive && setMacVoices(voices))
      .catch(() => alive && setMacVoices({ available: false, default_voice: DEFAULT_MACOS_VOICE, voices: [] }));
    return () => {
      alive = false;
    };
  }, []);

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
    if (voicebox && !status && !checking) void check();
  }, [voicebox, status, checking, check]);

  // Pick the only Voicebox voice, or drop one that no longer exists.
  useEffect(() => {
    if (!status?.reachable) return;
    const ids = status.profiles.map((profile) => profile.id);
    if (settings.profileId && ids.includes(settings.profileId)) return;
    const next = ids.length === 1 ? ids[0] : '';
    if (next !== settings.profileId) update({ profileId: next });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [status]);

  const speechTest = useSpeechTest();

  const [script, setScript] = useState('');
  const [exported, setExported] = useState<{ result: SpeechExport; name: string; wav: string | null } | null>(null);
  const [exportError, setExportError] = useState<string | null>(null);
  const scriptExport = useSpeechExport({
    onSaved: (saved, result, name) => setExported({ result, name, wav: saved.wav }),
    onFailure: (reason, detail) =>
      setExportError(
        reason === 'empty'
          ? s('scriptEmpty')
          : reason === 'no-voice'
            ? s('scriptUnavailable')
            : `${s('scriptFailed')} ${detail ?? ''}`.trim(),
      ),
  });
  const previewUrl = useMemo(() => (exported ? URL.createObjectURL(exported.result.wav) : null), [exported]);
  useEffect(() => () => {
    if (previewUrl) URL.revokeObjectURL(previewUrl);
  }, [previewUrl]);
  const exporting = scriptExport.progress;
  const saveScript = () => {
    setExported(null);
    setExportError(null);
    void scriptExport.start('script', script, 'script');
  };
  const testing = speechTest.testing;
  const testError = speechTest.error;
  const test = () => (testing ? speechTest.stop() : speechTest.start(s('sample')));
  const lexicon = settings.lexicon;
  const setLexicon = (next: PronunciationEntry[]) => update({ lexicon: next });
  const editEntry = (index: number, patch: Partial<PronunciationEntry>) =>
    setLexicon(lexicon.map((entry, i) => (i === index ? { ...entry, ...patch } : entry)));
  const testEntry = (entry: PronunciationEntry) => {
    if (testing) return speechTest.stop();
    // Said as written in this row (a spoken form is never changed again).
    const say = entry.say.trim();
    if (!entry.term.trim() || !say) return;
    return speechTest.start(say);
  };

  const toggleClass = (on: boolean) =>
    `relative h-6 w-11 shrink-0 rounded-full border transition-colors disabled:cursor-not-allowed disabled:opacity-60 ${
      on ? 'border-[var(--primary)] bg-[var(--primary)]' : 'border-[var(--hairline-strong)] bg-[var(--surface-3)]'
    }`;
  const buttonClass =
    'inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] px-3 text-[13px] text-[var(--ink)] transition hover:border-[var(--hairline-strong)] disabled:cursor-not-allowed disabled:opacity-50';
  const inputClass =
    'h-8 rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] px-2 text-[13px] text-[var(--ink)] outline-none focus:border-[var(--primary)]';
  const iconButtonClass =
    'inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] text-[var(--ink)] transition hover:border-[var(--hairline-strong)] disabled:cursor-not-allowed disabled:opacity-50';
  const rowClass =
    'settings-preference-row flex flex-col gap-3 border-b border-[var(--hairline)] px-4 py-3.5 sm:flex-row sm:items-center sm:justify-between';

  const Toggle = ({ id, on, onToggle }: { id: string; on: boolean; onToggle: () => void }) => (
    <button type="button" role="switch" aria-checked={on} aria-labelledby={id} onClick={onToggle} className={toggleClass(on)}>
      <span
        className={`absolute left-0.5 top-0.5 h-[18px] w-[18px] rounded-full bg-white shadow-sm transition-transform ${
          on ? 'translate-x-5' : 'translate-x-0'
        }`}
      />
    </button>
  );

  const engineOptions: DropdownSelectOption[] = [
    { id: 'macos', label: s('engineMac') },
    { id: 'voicebox-0.6B', label: s('engineVb06') },
    { id: 'voicebox-1.7B', label: s('engineVb17') },
  ];
  const macOptions: DropdownSelectOption[] = [
    { id: SYSTEM_MACOS_VOICE, label: s('systemVoice'), description: s('systemVoiceHint') },
    ...[...(macVoices?.voices ?? [])]
      .sort((a, b) => voiceRank(a.locale) - voiceRank(b.locale) || a.name.localeCompare(b.name))
      .map((voice) => ({ id: voice.name, label: voice.name, hint: voice.locale })),
  ];
  const profiles = status?.profiles ?? [];
  const reachable = status?.reachable ?? false;
  const statusText = checking
    ? s('checking')
    : reachable
      ? [s('connected'), status?.model_size && `${status.model_size} ${s('loadedModel')}`, status?.backend?.toUpperCase()]
          .filter(Boolean)
          .join(' · ')
      : s('notConnected');
  const canTest = !settings.muted && (voicebox ? reachable && Boolean(settings.profileId) : macVoices?.available !== false);
  const canExport = voicebox ? reachable && Boolean(settings.profileId) : macVoices?.available !== false;

  return (
    <div className="settings-content-panel space-y-4">
      <section className="space-y-2.5" aria-labelledby="speech-title">
        <h4 id="speech-title" className="settings-section-header">
          {s('title')}
        </h4>
        <p className="settings-row-description leading-snug">{s('intro')}</p>
        <div className="settings-list-group rounded-lg border">
          <div className={rowClass}>
            <div className="min-w-0">
              <p id="speech-sound-label" className="settings-row-title">{s('sound')}</p>
              <p className="settings-row-description mt-1 leading-snug">{s('soundDesc')}</p>
            </div>
            <Toggle id="speech-sound-label" on={!settings.muted} onToggle={() => update({ muted: !settings.muted })} />
          </div>
          <div className={rowClass}>
            <div className="min-w-0">
              <p id="speech-launch-label" className="settings-row-title">{s('launchMute')}</p>
              <p className="settings-row-description mt-1 leading-snug">{s('launchMuteDesc')}</p>
            </div>
            <Toggle
              id="speech-launch-label"
              on={settings.muteOnLaunch}
              onToggle={() => update({ muteOnLaunch: !settings.muteOnLaunch })}
            />
          </div>
          <div className={rowClass}>
            <div className="min-w-0">
              <p id="speech-manual-label" className="settings-row-title">{s('manual')}</p>
              <p className="settings-row-description mt-1 leading-snug">{s('manualDesc')}</p>
            </div>
            <Toggle id="speech-manual-label" on={settings.manual} onToggle={() => update({ manual: !settings.manual })} />
          </div>
          <div className={rowClass}>
            <div className="min-w-0">
              <p id="speech-auto-label" className="settings-row-title">{s('auto')}</p>
              <p className="settings-row-description mt-1 leading-snug">{s('autoDesc')}</p>
            </div>
            <Toggle id="speech-auto-label" on={settings.auto} onToggle={() => update({ auto: !settings.auto })} />
          </div>
          <div className={`${rowClass} border-b-0`}>
            <div className="min-w-0">
              <p id="speech-only-me-label" className="settings-row-title">{s('onlyToMe')}</p>
              <p className="settings-row-description mt-1 leading-snug">{s('onlyToMeDesc')}</p>
            </div>
            <Toggle
              id="speech-only-me-label"
              on={settings.onlyToMe}
              onToggle={() => update({ onlyToMe: !settings.onlyToMe })}
            />
          </div>
        </div>
      </section>

      <section className="space-y-2.5">
        <div className="settings-list-group rounded-lg border">
          <div className={rowClass}>
            <div className="min-w-0">
              <p className="settings-row-title">{s('engine')}</p>
              <p className="settings-row-description mt-1 leading-snug">{s('engineDesc')}</p>
            </div>
            <DropdownSelect
              value={settings.engine}
              options={engineOptions}
              showSearch={false}
              placeholder={s('engine')}
              onChange={(value) => update({ engine: value as SpeechEngine })}
              className="w-full shrink-0 sm:w-[220px]"
            />
          </div>

          {!voicebox && (
            <div className={rowClass}>
              <div className="min-w-0">
                <p className="settings-row-title">{s('macVoice')}</p>
                <p className="settings-row-description mt-1 leading-snug">
                  {macVoices?.available === false ? s('macUnavailable') : s('macVoiceDesc')}
                </p>
              </div>
              <DropdownSelect
                value={settings.macosVoice}
                options={macOptions}
                showSearch
                disabled={!macVoices?.available}
                placeholder={settings.macosVoice === SYSTEM_MACOS_VOICE ? s('systemVoice') : settings.macosVoice}
                onChange={(value) => update({ macosVoice: value })}
                className="w-full shrink-0 sm:w-[220px]"
                maxPanelHeightClassName="max-h-[240px]"
              />
            </div>
          )}

          {voicebox && (
            <>
              <div className={rowClass}>
                <div className="min-w-0">
                  <p className="settings-row-title">{s('connection')}</p>
                  <p
                    role="status"
                    className={`settings-row-description mt-1 leading-snug ${!checking && !reachable ? 'text-[var(--danger)]' : ''}`}
                  >
                    {statusText}
                  </p>
                  {!checking && !reachable && status?.error && (
                    <p className="settings-row-description mt-1 break-all text-xs opacity-70">{status.error}</p>
                  )}
                </div>
                <button type="button" className={buttonClass} disabled={checking} onClick={() => void check()}>
                  {checking ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <RefreshCw className="h-3.5 w-3.5" />}
                  {s('recheck')}
                </button>
              </div>
              <div className={rowClass}>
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
                  className="w-full shrink-0 sm:w-[220px]"
                />
              </div>
              <div className={rowClass}>
                <div className="min-w-0">
                  <p className="settings-row-title">{s('language')}</p>
                  <p className="settings-row-description mt-1 leading-snug">{s('languageDesc')}</p>
                </div>
                <DropdownSelect
                  value={settings.language}
                  options={[
                    { id: 'auto', label: s('autoLang') },
                    ...Object.entries(LANGUAGE_LABELS).map(([id, label]) => ({ id, label })),
                  ]}
                  showSearch={false}
                  placeholder={s('language')}
                  onChange={(value) => update({ language: value as VoiceboxLanguage })}
                  className="w-full shrink-0 sm:w-[220px]"
                />
              </div>
            </>
          )}

          <div className={rowClass}>
            <div className="min-w-0">
              <p className="settings-row-title">{s('rate')}</p>
              <p className="settings-row-description mt-1 leading-snug">{s('rateDesc')}</p>
            </div>
            <DropdownSelect
              value={String(settings.rate)}
              options={SPEECH_RATES.map((rate) => ({ id: String(rate), label: `${rate.toFixed(1)}x` }))}
              showSearch={false}
              placeholder={s('rate')}
              onChange={(value) => update({ rate: Number(value) })}
              className="w-full shrink-0 sm:w-[220px]"
            />
          </div>

          <div className="settings-preference-row flex items-center justify-between gap-4 px-4 py-3.5">
            <div className="min-w-0">
              <p className="settings-row-title">{s('test')}</p>
              <p className="settings-row-description mt-1 leading-snug">
                {settings.muted ? s('testMuted') : s('testDesc')}
              </p>
              {testError && (
                <p role="alert" className="mt-1 break-all text-xs text-[var(--danger)]">
                  {s('testFailed')} {testError}
                </p>
              )}
            </div>
            <button type="button" className={buttonClass} disabled={!canTest && !testing} onClick={() => void test()}>
              {testing ? <Square className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
              {testing ? s('stop') : s('test')}
            </button>
          </div>
        </div>
      </section>

      <section className="space-y-2.5" aria-labelledby="speech-script-title">
        <h4 id="speech-script-title" className="settings-section-header">
          {s('script')}
        </h4>
        <p className="settings-row-description leading-snug">{s('scriptDesc')}</p>
        <div className="settings-list-group space-y-3 rounded-lg border px-4 py-3.5">
          <textarea
            value={script}
            onChange={(event) => setScript(event.target.value)}
            placeholder={s('scriptPlaceholder')}
            aria-label={s('script')}
            rows={6}
            className="w-full resize-y rounded-md border border-[var(--hairline)] bg-[var(--surface-1)] p-2 text-[13px] leading-relaxed text-[var(--ink)] outline-none focus:border-[var(--primary)]"
          />
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="settings-row-description min-w-0" aria-live="polite">
              {exporting
                ? `${s('scriptProgress')} ${exporting.total > 0 ? `${exporting.done}/${exporting.total}` : '…'}`
                : !canExport
                  ? s('scriptUnavailable')
                  : ''}
            </p>
            {exporting ? (
              <button type="button" className={buttonClass} onClick={scriptExport.cancel}>
                <Square className="h-3.5 w-3.5" />
                {s('scriptCancel')}
              </button>
            ) : (
              <button
                type="button"
                className={buttonClass}
                disabled={!canExport || !script.trim()}
                onClick={saveScript}
              >
                <FileAudio className="h-3.5 w-3.5" />
                {s('scriptSave')}
              </button>
            )}
          </div>
          {exportError && (
            <p role="alert" className="break-all text-xs text-[var(--danger)]">
              {exportError}
            </p>
          )}
          {exported && previewUrl && (
            <div className="space-y-2">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <p className="settings-row-description min-w-0 break-all">
                  {exported.wav ? s('scriptSaved') : s('scriptDownloaded')} {exported.name}.wav / .srt
                </p>
                {exported.wav && (
                  <button
                    type="button"
                    className={buttonClass}
                    onClick={() => void openInSystemFileManager(exported.wav!)}
                  >
                    <FolderOpen className="h-3.5 w-3.5" />
                    {s('scriptReveal')}
                  </button>
                )}
              </div>
              <SpeechExportPreview url={previewUrl} muted={settings.muted} mutedLabel={s('previewMuted')} />
            </div>
          )}
        </div>
      </section>

      <section className="space-y-2.5" aria-labelledby="speech-lexicon-title">
        <h4 id="speech-lexicon-title" className="settings-section-header">
          {s('lexicon')}
        </h4>
        <p className="settings-row-description leading-snug">{s('lexiconDesc')}</p>
        <div className="settings-list-group rounded-lg border">
          <div className={rowClass}>
            <div className="min-w-0">
              <p id="speech-acronyms-label" className="settings-row-title">{s('spellAcronyms')}</p>
              <p className="settings-row-description mt-1 leading-snug">{s('spellAcronymsDesc')}</p>
            </div>
            <Toggle
              id="speech-acronyms-label"
              on={settings.spellAcronyms}
              onToggle={() => update({ spellAcronyms: !settings.spellAcronyms })}
            />
          </div>
          <div className="space-y-2 border-b border-[var(--hairline)] px-4 py-3.5">
            {lexicon.length === 0 && <p className="settings-row-description">{s('noTerms')}</p>}
            {lexicon.map((entry, index) => (
              <div key={index} className="flex items-center gap-2">
                <input
                  type="text"
                  value={entry.term}
                  maxLength={MAX_TERM_CHARS}
                  placeholder={s('term')}
                  aria-label={s('term')}
                  onChange={(event) => editEntry(index, { term: event.target.value })}
                  className={`${inputClass} w-[40%]`}
                />
                <input
                  type="text"
                  value={entry.say}
                  maxLength={MAX_SAY_CHARS}
                  placeholder={s('say')}
                  aria-label={s('say')}
                  onChange={(event) => editEntry(index, { say: event.target.value })}
                  className={`${inputClass} min-w-0 flex-1`}
                />
                <button
                  type="button"
                  title={s('test')}
                  aria-label={s('test')}
                  className={iconButtonClass}
                  disabled={(!entry.term.trim() || !entry.say.trim() || !canTest) && !testing}
                  onClick={() => void testEntry(entry)}
                >
                  {testing ? <Square className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
                </button>
                <button
                  type="button"
                  title={s('removeTerm')}
                  aria-label={s('removeTerm')}
                  className={iconButtonClass}
                  onClick={() => setLexicon(lexicon.filter((_, i) => i !== index))}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              </div>
            ))}
          </div>
          <div className="flex flex-wrap items-center justify-end gap-2 px-4 py-3">
            <button
              type="button"
              className={buttonClass}
              onClick={() => setLexicon(DEFAULT_LEXICON.map((entry) => ({ ...entry })))}
            >
              <RotateCcw className="h-3.5 w-3.5" />
              {s('resetLexicon')}
            </button>
            <button
              type="button"
              className={buttonClass}
              disabled={lexicon.length >= MAX_LEXICON_ENTRIES}
              onClick={() => setLexicon([...lexicon, { term: '', say: '' }])}
            >
              <Plus className="h-3.5 w-3.5" />
              {s('addTerm')}
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}
