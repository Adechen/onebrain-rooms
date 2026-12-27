// Run with: pnpm exec tsx src/lib/voicebox.test.ts
import assert from 'node:assert/strict';
import { MAX_SPEAK_CHARS, resolveVoiceboxLanguage, speakableText } from './voicebox';

// Speakable text: code and markup go, the words stay.
assert.equal(
  speakableText('## 結論\n\n**修好了**，見 [PR](https://x.y/1)。\n\n```ts\nconst a = 1;\n```\n\n- 第一點\n- 用 `cargo test`'),
  '結論\n\n修好了，見 PR。\n\n第一點\n用 cargo test',
);
// Tables are skipped, also without outer pipes and while a row still streams.
assert.equal(speakableText('前面。\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n後面。'), '前面。\n\n後面。');
assert.equal(speakableText('a | b\n--- | ---\n'), 'a b');
assert.equal(speakableText('前面。\n| 還在串流的列。'), '前面。');
assert.equal(speakableText('上\n\n---\n\n下'), '上\n\n下');
// Addresses, paths and hashes are shortened or dropped.
assert.equal(speakableText('見 https://www.example.com/a/b?c=1 說明'), '見 example.com 說明');
// What follows an address stays: Chinese punctuation, words with no space, a full stop.
assert.equal(speakableText('詳見 https://example.com/docs。請先關閉電源。'), '詳見 example.com。請先關閉電源。');
assert.equal(speakableText('網址https://example.com/a，然後重開'), '網址example.com，然後重開');
assert.equal(speakableText('到https://example.com/a?b=1下載'), '到example.com下載');
assert.equal(speakableText('See https://example.com/a. Then reboot.'), 'See example.com. Then reboot.');
assert.equal(speakableText('改了 `frontend/src/lib/speech.ts` 和 /usr/bin/say'), '改了 speech.ts 和 say');
assert.equal(speakableText('src/main.rs 跟 ./run.sh'), 'main.rs 跟 run.sh');
// Slashes that are not paths stay.
assert.equal(speakableText('0.6B/1.7B、TCP/IP、en/zh/tw、上班/在家'), '0.6B/1.7B、TCP/IP、en/zh/tw、上班/在家');
assert.equal(speakableText('commit 5e547c7 與 160a986 已審查'), 'commit 與 已審查');
assert.equal(speakableText('decade 1234567 STM32F407 不動'), 'decade 1234567 STM32F407 不動');
// The @member a message (or a line) opens with is not read.
assert.equal(speakableText('@you 已完成。\n@codex 請審查。'), '已完成。\n請審查。');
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
