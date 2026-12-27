import assert from 'node:assert/strict';
import {
  liveStructuredReplyText,
  liveStructuredSends,
  streamingStructuredReplyFromLines,
  streamingStructuredReplyText,
} from './streamingReply';
import { parseStructuredAgentReply } from './parseStructuredReply';

const read = streamingStructuredReplyText;

// Plain replies, including Markdown that opens with a link, are left alone.
assert.equal(read('Hello there'), null);
assert.equal(read('[link](https://example.com) text'), null);
assert.equal(read('[1, 2'), null);

// A protocol reply with nothing to show yet stays empty.
assert.equal(read('['), '');
assert.equal(read('[\n  {"type":"se'), '');
assert.equal(read('[{"type":"send","to":"you","content":"'), '');

// The send content so far, unescaped, cut wherever the stream is.
assert.equal(read('[{"type":"send","to":"you","content":"第一行\\n第二'), '第一行\n第二');
assert.equal(read('[{"type":"send","content":"say \\"hi\\" \\\\ ok'), 'say "hi" \\ ok');
// An escape cut in half is dropped until the rest arrives.
assert.equal(read('[{"type":"send","content":"a\\'), 'a');
assert.equal(read('[{"type":"send","content":"a\\u4e'), 'a');
assert.equal(read('[{"type":"send","content":"a\\u4e2d'), 'a中');

// Key order does not matter, and non-send items are not shown.
assert.equal(read('[{"content":"先寫內容","type":"send"},{"type":"record","content":"內部'), '先寫內容');
assert.equal(read('[{"type":"record","content":"note"},{"type":"send","content":"回覆'), '回覆');
// A send whose type is still arriving is not shown yet.
assert.equal(read('[{"content":"x","type":"se'), '');

// Non-string values (arrays, numbers, objects) are skipped.
assert.equal(
  read('[{"type":"send","to":["you","codex"],"meta":{"a":[1,"]"]},"n":3,"content":"ok'),
  'ok',
);

// Two sends join the way the finished reply joins them.
const full =
  '[{"type":"send","to":"you","content":"甲\\n**乙**"},{"type":"record","content":"r"},{"type":"send","to":"you","content":"丙"}]';
const finished = parseStructuredAgentReply(full);
assert.equal(finished.kind, 'structured');
assert.equal(read(full), finished.kind === 'structured' ? finished.replyText : '');

// Every prefix of a finished reply streams into a prefix of its final text.
for (let end = 1; end <= full.length; end += 1) {
  const partial = read(full.slice(0, end));
  assert.notEqual(partial, null, `prefix ${end}`);
  assert.ok(
    (finished.kind === 'structured' ? finished.replyText : '').startsWith(partial!),
    `prefix ${end}: ${JSON.stringify(partial)}`,
  );
}

console.log('streamingReply tests passed');

// ---- Fenced replies -------------------------------------------------------
assert.equal(read('```'), '');
assert.equal(read('```js'), '');
assert.equal(read('```json\n[{"type":"send","content":"圍欄內'), '圍欄內');
assert.equal(read('`code` text'), null);

// ---- From assistant activity lines ------------------------------------------
const { streamingStructuredReplyFromLines: fromLines } = await import('./streamingReply');
assert.equal(fromLines([]), null);
assert.equal(fromLines(['I will look at the files first.']), null);
assert.equal(
  fromLines(['I will look at the files first.', '[', '{"type":"send","to":"you","content":"看完了\\n結論', ]),
  '看完了\n結論',
);
assert.equal(fromLines(['```json', '[{"type":"send","content":"a"},', '{"type":"send","content":"b']), 'a\n\nb');
// A nested array opening on its own line does not hide the reply.
assert.equal(
  fromLines(['[', '{"type":"send","content":"回覆"},', '{"type":"artifact","content":', '[', '"a.ts"']),
  '回覆',
);
assert.equal(fromLines(['[']), '');
// Content aliases stream like content; an explicit `content` wins.
assert.equal(
  streamingStructuredReplyText('[{"type":"send","to":"user","text":"hello"}]'),
  'hello',
);
assert.equal(
  streamingStructuredReplyText('[{"type":"send","to":"user","text":"alias","content":"real"}]'),
  'real',
);
assert.equal(streamingStructuredReplyText('[{"type":"send","to":"user","message":"部分'), '部分');

console.log('streamingReply line tests passed');

// The line path follows the same rule as the word-by-word stream: a longer
// complete example before the reply never wins over it.
assert.equal(
  streamingStructuredReplyFromLines([
    'Example:',
    '[{"type":"send","to":"you","content":"This is a longer example reply"}]',
    'Reply:',
    '[{"type":"send","to":"you","content":"Actual"}]',
  ]),
  'Actual',
);

// A fence alone, before the `[`, shows nothing rather than null (which
// would fall back to the raw text), on both the word and the line path.
assert.equal(liveStructuredReplyText('```json\n'), '');
assert.equal(liveStructuredReplyText('```'), '');
assert.equal(streamingStructuredReplyFromLines(['```json']), '');
assert.equal(liveStructuredReplyText('plain text'), null);
console.log('streamingReply fence tests passed');

// The sends so far, with their recipient once it has arrived.
assert.equal(liveStructuredSends('plain text'), null);
assert.deepEqual(liveStructuredSends('```json\n'), []);
assert.deepEqual(
  liveStructuredSends('[{"type":"send","to":"codex","content":"審查"},{"type":"record","content":"x"},{"type":"send","to":"you","content":"好了，正'),
  [
    { to: 'codex', content: '審查', complete: true },
    { to: 'you', content: '好了，正', complete: false },
  ],
);
// The recipient written after the content is unknown until it arrives.
assert.deepEqual(liveStructuredSends('[{"type":"send","content":"先內容","to":"yo'), [
  { to: undefined, content: '先內容', complete: true },
]);
// Same pick as the reply text: the reply wins over an example before it.
assert.deepEqual(
  liveStructuredSends('Example: [{"type":"send","to":"codex","content":"ex"}]\n[{"type":"send","to":"you","content":"real"}]'),
  [{ to: 'you', content: 'real', complete: true }],
);
console.log('streamingReply send tests passed');
