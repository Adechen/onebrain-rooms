import assert from 'node:assert/strict';
import { renderToStaticMarkup } from 'react-dom/server';
import { ContextHighNotice } from './ContextHighNotice';
import type { Member, Message } from '@/types';

const member = (id: string, name: string, agentSessionId?: string): Member => ({
  id, name, agentSessionId, avatar: '', status: 'on', roleDetail: '', modelName: '',
});
const reply = (sessionAgentId: string, used: number, sessionId: string): Message => ({
  id: sessionId, avatar: '', sender: '', time: '', text: '', sessionAgentId,
  contextUsage: { used, window: 1_000_000, sessionId },
});
const t = (key: string, values?: Record<string, string | number>) => `${key}${values ? JSON.stringify(values) : ''}`;
const render = (members: Member[], messages: Message[]) => renderToStaticMarkup(
  <ContextHighNotice sessionId="chat" members={members} messages={messages} onReset={() => {}} onDone={() => {}} t={t} />,
);
const messages = [reply('a', 215_000, 's1'), reply('b', 240_000, 's2')];

const one = render([member('a', '@claude', 's1')], messages);
assert.match(one, /claude \(215/);
assert.match(one, />context\.reset</);

// Several members share one notice, each with a named button.
const two = render([member('a', '@claude', 's1'), member('b', '@antigravity', 's2')], messages);
assert.equal(two.match(/role="status"/g)?.length, 1);
assert.equal(two.match(/context\.resetNamed/g)?.length, 2);
assert.equal(two.match(/context\.dismiss/g)?.length, 1);

// Gone as soon as the member is reset.
assert.equal(render([member('a', '@claude')], messages), '');

console.log('ContextHighNotice tests passed');
