// Run with: pnpm exec tsx src/lib/voiceInput.test.ts
import assert from 'node:assert/strict';
import { insertSpokenText, startVoiceInput, voiceLanguage } from './voiceInput';

assert.equal(voiceLanguage('zh-Hant'), 'zh-TW');
assert.equal(voiceLanguage('zh-TW'), 'zh-TW');
assert.equal(voiceLanguage('zh-Hans'), 'zh-CN');
assert.equal(voiceLanguage('en'), 'en-US');

assert.equal(insertSpokenText('', ' hello ', ''), 'hello');
assert.equal(insertSpokenText('say', 'hello', 'now'), 'say hello now');
assert.equal(insertSpokenText('請', '繼續做', '，謝謝'), '請繼續做，謝謝');
assert.equal(insertSpokenText('@codex ', 'check this', ''), '@codex check this');

class FakeRecognition {
  static last: FakeRecognition;
  lang = '';
  continuous = false;
  interimResults = false;
  aborted = false;
  onresult: ((event: { results: { length: number; 0: { transcript: string } }[] }) => void) | null = null;
  onerror: ((event: { error: string }) => void) | null = null;
  onend: (() => void) | null = null;
  constructor() {
    FakeRecognition.last = this;
  }
  start() {}
  stop() {
    this.onend?.();
  }
  abort() {
    this.aborted = true;
    this.onerror?.({ error: 'aborted' });
    this.onend?.();
  }
  say(...parts: string[]) {
    this.onresult?.({ results: parts.map((transcript) => ({ length: 1, 0: { transcript } })) });
  }
}

const listen = (view: object = {}) => {
  const texts: string[] = [];
  const ends: string[] = [];
  const input = startVoiceInput(
    { lang: 'zh-Hant', onText: (text) => texts.push(text), onEnd: (end) => ends.push(end) },
    { webkitSpeechRecognition: FakeRecognition, isSecureContext: true, ...view } as never,
  );
  return { input, texts, ends, recognition: FakeRecognition.last };
};

// Not offered without recognition, without HTTPS, or in the Mac app.
assert.equal(listen({ webkitSpeechRecognition: undefined }).input, null);
assert.equal(listen({ isSecureContext: false }).input, null);
assert.equal(listen({ __TAURI__: {} }).input, null);

const spoken = listen();
assert.equal(spoken.recognition.lang, 'zh-TW');
assert.equal(spoken.recognition.continuous, true);
spoken.recognition.say('請');
spoken.recognition.say('請繼續', '做');
spoken.input?.stop();
assert.deepEqual(spoken.texts, ['請', '請繼續做']);
assert.deepEqual(spoken.ends, ['done']);

assert.equal(listen({ navigator: { userAgent: 'Linux; Android 15' } }).recognition.continuous, false);

// One end report, even when the browser sends both an error and an end.
const denied = listen();
denied.recognition.onerror?.({ error: 'not-allowed' });
denied.recognition.onend?.();
assert.deepEqual(denied.ends, ['unavailable']);

const silent = listen();
silent.recognition.onerror?.({ error: 'no-speech' });
silent.recognition.onend?.();
assert.deepEqual(silent.ends, ['nothing-heard']);

const cancelled = listen();
cancelled.input?.cancel();
cancelled.recognition.say('late');
assert.deepEqual([cancelled.texts, cancelled.ends, cancelled.recognition.aborted], [[], [], true]);

console.log('voiceInput tests passed');
