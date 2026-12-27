// Run with: pnpm exec tsx src/lib/voicebox.test.ts
import assert from 'node:assert/strict';
import {
  DEFAULT_VOICEBOX_SETTINGS,
  MAX_SPEAK_CHARS,
  VOICEBOX_SETTINGS_KEY,
  loadVoiceboxSettings,
  parseVoiceboxSettings,
  resolveVoiceboxLanguage,
  saveVoiceboxSettings,
  speakableText,
} from './voicebox';

// Settings: anything broken or unknown falls back to the defaults.
assert.deepEqual(parseVoiceboxSettings(null), DEFAULT_VOICEBOX_SETTINGS);
assert.deepEqual(parseVoiceboxSettings('not json'), DEFAULT_VOICEBOX_SETTINGS);
assert.deepEqual(
  parseVoiceboxSettings('{"enabled":"yes","profileId":3,"language":"de"}'),
  DEFAULT_VOICEBOX_SETTINGS,
);
assert.deepEqual(
  parseVoiceboxSettings('{"enabled":true,"profileId":"p1","language":"zh"}'),
  { enabled: true, profileId: 'p1', language: 'zh' },
);

const store = new Map<string, string>();
const storage = {
  getItem: (key: string) => store.get(key) ?? null,
  setItem: (key: string, value: string) => void store.set(key, value),
};
assert.deepEqual(loadVoiceboxSettings(storage), DEFAULT_VOICEBOX_SETTINGS);
saveVoiceboxSettings({ enabled: true, profileId: 'p1', language: 'auto' }, storage);
assert.ok(store.has(VOICEBOX_SETTINGS_KEY));
assert.deepEqual(loadVoiceboxSettings(storage), {
  enabled: true,
  profileId: 'p1',
  language: 'auto',
});
const throwing = {
  getItem: () => {
    throw new Error('blocked');
  },
  setItem: () => undefined,
};
assert.deepEqual(loadVoiceboxSettings(throwing), DEFAULT_VOICEBOX_SETTINGS);

// Speakable text: code and markup go, the words stay.
assert.equal(
  speakableText('## 結論\n\n**修好了**，見 [PR](https://x.y/1)。\n\n```ts\nconst a = 1;\n```\n\n- 第一點\n- 用 `cargo test`'),
  '結論\n\n修好了，見 PR。\n\n第一點\n用 cargo test',
);
assert.equal(speakableText('| a | b |\n|---|---|\n| 1 | 2 |'), 'a b\n1 2');
assert.equal(speakableText('<br>![img](a.png)'), '');
assert.equal(speakableText('unfinished ```code'), 'unfinished');
const long = '字'.repeat(MAX_SPEAK_CHARS + 10);
assert.equal(Array.from(speakableText(long)).length, MAX_SPEAK_CHARS);
// Cut by characters, not UTF-16 units: an emoji is never split in half.
assert.equal(speakableText('😀😀😀', 2), '😀😀');

// Language: the setting wins, otherwise guessed from the script.
assert.equal(resolveVoiceboxLanguage('hello', 'zh'), 'zh');
assert.equal(resolveVoiceboxLanguage('測試一下', 'auto'), 'zh');
assert.equal(resolveVoiceboxLanguage('テストです', 'auto'), 'ja');
assert.equal(resolveVoiceboxLanguage('漢字とかな', 'auto'), 'ja');
assert.equal(resolveVoiceboxLanguage('안녕하세요', 'auto'), 'ko');
assert.equal(resolveVoiceboxLanguage('All tests pass', 'auto'), 'en');

console.log('voicebox tests passed');
