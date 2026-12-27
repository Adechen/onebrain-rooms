// Run with: pnpm exec tsx src/lib/voicebox.test.ts
import assert from 'node:assert/strict';
import { MAX_SPEAK_CHARS, resolveVoiceboxLanguage, speakableText } from './voicebox';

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
