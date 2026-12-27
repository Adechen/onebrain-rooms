// Run with: pnpm exec tsx src/lib/pronunciation.test.ts
import assert from 'node:assert/strict';
import {
  applyPronunciation,
  DEFAULT_LEXICON,
  MAX_LEXICON_ENTRIES,
  MAX_SAY_CHARS,
  MAX_TERM_CHARS,
  parseLexicon,
  pronounce,
  type PronunciationSettings,
} from './pronunciation';

const on: PronunciationSettings = { lexicon: DEFAULT_LEXICON, spellAcronyms: true };
const say = (text: string, settings: PronunciationSettings = on, final = true) =>
  applyPronunciation(text, settings, final);

// Saved dictionaries are checked entry by entry.
assert.deepEqual(parseLexicon(undefined), DEFAULT_LEXICON, 'nothing saved: the defaults');
assert.deepEqual(parseLexicon('bogus'), DEFAULT_LEXICON);
assert.deepEqual(parseLexicon([]), [], 'all removed stays removed');
assert.deepEqual(
  parseLexicon([{ term: 'BOM', say: '物料表' }, { term: 1, say: 'x' }, null, 'x', { term: '', say: '' }]),
  [{ term: 'BOM', say: '物料表' }, { term: '', say: '' }],
  'bad entries dropped; an empty row being edited is kept',
);
assert.equal(parseLexicon(Array.from({ length: 300 }, () => ({ term: 'a', say: 'b' }))).length, MAX_LEXICON_ENTRIES);
const long = parseLexicon([{ term: '字'.repeat(99), say: '音'.repeat(199) }])[0];
assert.equal(long.term.length, MAX_TERM_CHARS);
assert.equal(long.say.length, MAX_SAY_CHARS);
// The defaults are copies: editing a loaded one never changes them.
parseLexicon(undefined)[0].say = 'changed';
assert.equal(DEFAULT_LEXICON[0].say, 'S T M 三十二');

// Terms are replaced as whole words, next to Chinese too.
assert.equal(say('用STM32做，MOSFET 燒了'), '用S T M 三十二做，MOS FET 燒了');
assert.equal(say('I²C 跟 I2C 一樣'), 'I square C 跟 I square C 一樣');
assert.equal(say('STM32F407 與 xSTM32 不動'), 'STM32F407 與 xSTM32 不動', 'inside a longer word: left alone');
assert.equal(say('STM32'), 'S T M 三十二', 'at the very end of a finished text');
// The longer term wins; what replaced a word is not changed again.
const both: PronunciationSettings = {
  lexicon: [{ term: 'STM32', say: 'short' }, { term: 'STM32F4', say: 'long' }],
  spellAcronyms: true,
};
assert.equal(say('STM32F4 和 STM32', both), 'long 和 short');
assert.equal(say('MOSFET'), 'MOS FET', 'not spelled as M O S F E T');
assert.equal(
  say('BOM', { lexicon: [{ term: 'BOM', say: 'PCB' }], spellAcronyms: true }),
  'PCB',
  'a spoken form is never replaced again',
);
// Case counts; empty terms and duplicates are ignored (the first wins).
assert.equal(say('stm32 Stm32'), 'stm32 Stm32');
assert.equal(
  say('BOM', { lexicon: [{ term: ' ', say: 'x' }, { term: 'BOM', say: '一' }, { term: 'BOM', say: '二' }], spellAcronyms: false }),
  '一',
);
// Terms with symbols are matched as written.
assert.equal(say('用 C++ 寫', { lexicon: [{ term: 'C++', say: 'C plus plus' }], spellAcronyms: false }), '用 C plus plus 寫');

// An entry with nothing to say yet (still being typed) is skipped: the term
// is read as written, or spelled when it is an acronym.
assert.equal(say('請檢查 STM32 電源。', { lexicon: [{ term: 'STM32', say: ' ' }], spellAcronyms: true }), '請檢查 STM32 電源。');
assert.equal(say('BOM', { lexicon: [{ term: 'BOM', say: '' }], spellAcronyms: true }), 'B O M');
assert.equal(
  say('BOM', { lexicon: [{ term: 'BOM', say: '' }, { term: 'BOM', say: '物料表' }], spellAcronyms: false }),
  '物料表',
);

// Short all-capital words are spelled; longer, mixed or with digits are not.
assert.equal(say('LDO、UART、PCB 與 BOM。'), 'L D O、U A R T、P C B 與 B O M。');
assert.equal(say('I 和 USBC 跟 ABCDEF、LDOs、RS485'), 'I 和 U S B C 跟 ABCDEF、LDOs、RS485');
assert.equal(say('LDO 與 STM32', { lexicon: DEFAULT_LEXICON, spellAcronyms: false }), 'LDO 與 S T M 三十二');
assert.equal(say('LDO', { lexicon: [], spellAcronyms: false }), 'LDO', 'nothing to do');

// While streaming, the last word may be cut off: it waits for what follows.
assert.equal(say('看 ST', on, false), '看 ST');
assert.equal(say('看 STM32', on, false), '看 STM32');
assert.equal(say('看 STM32 板', on, false), '看 S T M 三十二 板');
// A word that may still grow into a longer term waits too.
const spaced: PronunciationSettings = { lexicon: [{ term: 'A B', say: '長' }, { term: 'A', say: '短' }], spellAcronyms: false };
assert.equal(say('A ', spaced, false), 'A ');
assert.equal(say('A B', spaced, false), 'A B');
assert.equal(say('A B。', spaced, false), '長。');
assert.equal(say('A C', spaced, false), '短 C');
assert.equal(say('A', spaced, true), '短');
// Whatever order the entries are in.
const reversed: PronunciationSettings = { lexicon: [...spaced.lexicon].reverse(), spellAcronyms: false };
assert.equal(say('A B 與 A', reversed), '長 與 短');
const settledOf = (...args: Parameters<typeof pronounce>) => {
  const { text, settled } = pronounce(...args);
  return { text, settled };
};
// Segments: each replaced word on its own, the rest as written.
assert.deepEqual(pronounce('用 LDO 與 STM32', on, true).segments, [
  { written: '用 ', spoken: '用 ' },
  { written: 'LDO', spoken: 'L D O' },
  { written: ' 與 ', spoken: ' 與 ' },
  { written: 'STM32', spoken: 'S T M 三十二' },
]);
assert.deepEqual(pronounce('無', { lexicon: [], spellAcronyms: false }, true).segments, [{ written: '無', spoken: '無' }]);
assert.deepEqual(pronounce('', on, true).segments, []);
// What is settled while streaming: everything before the words at the end.
assert.deepEqual(settledOf('甲ST', on, false), { text: '甲ST', settled: 1 });
assert.deepEqual(settledOf('換 LDO 與', on, false), { text: '換 L D O 與', settled: 9 });
assert.deepEqual(settledOf('A ', spaced, false), { text: 'A ', settled: 0 });
assert.deepEqual(settledOf('x A C', spaced, false), { text: 'x 短 C', settled: 4 });
assert.deepEqual(settledOf('換 LDO', { lexicon: [], spellAcronyms: false }, false), { text: '換 LDO', settled: 5 });
assert.equal(pronounce('LDO', on, true).settled, Infinity);
// Only from a word start; a complete term inside or after the unsettled
// words waits with them.
const abc = (lexicon: { term: string; say: string }[]) => ({ lexicon, spellAcronyms: false });
assert.deepEqual(settledOf('XA B', abc([{ term: 'A B C', say: '長' }]), false), { text: 'XA B', settled: 3 });
assert.deepEqual(settledOf('X A ', abc([{ term: 'X A', say: '一' }, { term: 'A B C', say: '二' }]), false), {
  text: 'X A ',
  settled: 0,
});
assert.deepEqual(settledOf('A B ', abc([{ term: 'A B C', say: '長' }, { term: 'B', say: '乙' }]), false), {
  text: 'A B ',
  settled: 0,
});

// Each streamed prefix is a prefix of the next once a word is complete.
{
  const full = '我們用 STM32F4 和 STM32，LDO 選 MOSFET 驅動 I2C 匯流排。';
  let previous = '';
  for (let end = 1; end <= full.length; end += 1) {
    const now = say(full.slice(0, end), on, false);
    const stable = previous.slice(0, Math.max(0, previous.length - 8));
    assert.ok(now.startsWith(stable), `prefix kept at ${end}: ${now}`);
    previous = now;
  }
  assert.equal(say(full), '我們用 STM32F4 和 S T M 三十二，L D O 選 MOS FET 驅動 I square C 匯流排。');
}

console.log('pronunciation tests passed');
