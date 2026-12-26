import assert from 'node:assert/strict';
import { renderToStaticMarkup } from 'react-dom/server';
import type { BackendChatSkill, InstalledNativeSkill } from '@/types';
import { MemberSkills, missingSkillIds, toggleSkillId, usableSkills } from './MemberSkills';

const skill = (id: string, name: string, description = ''): BackendChatSkill => ({
  id, name, description, content: '', trigger_type: 'manual', trigger_keywords: [], enabled: true,
  source: 'native', source_url: null, version: '1', author: null, tags: [],
} as unknown as BackendChatSkill);
const installed = [skill('a', 'namecard-lookup', 'Business cards'), skill('b', 'xref-lookup')];
const render = (props: Partial<Parameters<typeof MemberSkills>[0]>) =>
  renderToStaticMarkup(
    <MemberSkills skills={installed} loading={false} error={null} selected={[]}
      disabled={false} onChange={() => {}} t={key => key} {...props} />,
  );
const switches = (markup: string) => markup.match(/<input[^>]*role="switch"[^>]*>/g) ?? [];

// One switch per installed skill, with its description.
const off = render({});
assert.equal(switches(off).length, 2);
assert.ok(switches(off).every(input => !input.includes('checked')));
assert.ok(off.includes('namecard-lookup') && off.includes('Business cards'));

// A selected skill shows as on.
assert.equal(switches(render({ selected: ['b'] })).filter(input => input.includes('checked')).length, 1);

// A selected skill that is gone stays listed, on, so it can be cleared.
const gone = render({ selected: ['a', 'zzz'] });
assert.equal(switches(gone).length, 3);
assert.ok(gone.includes('zzz') && gone.includes('teamPage.skills.missing'));
assert.deepEqual(missingSkillIds(['a', 'zzz'], installed), ['zzz']);

// Loading, errors and an empty runtime say so instead of listing switches.
assert.ok(render({ loading: true }).includes('teamPage.skills.loading'));
assert.equal(switches(render({ loading: true, selected: ['zzz'] })).length, 0);
assert.ok(render({ error: 'boom' }).includes('boom'));
assert.ok(render({ skills: [] }).includes('teamPage.skills.noneInstalled'));

// A skill turned off for the runtime is not offered; if already selected it
// shows as missing, still on, so it can be cleared.
const native = (s: BackendChatSkill, enabled: boolean): InstalledNativeSkill =>
  ({ skill: s, enabled, can_toggle: true, native_path: `/skills/${s.name}`, config_path: null });
const offered = usableSkills([native(installed[0], true), native(installed[1], false)]);
assert.deepEqual(offered.map(s => s.id), ['a']);
const turnedOff = render({ skills: offered, selected: ['b'] });
assert.equal(switches(turnedOff).length, 2);
assert.ok(turnedOff.includes('teamPage.skills.missing'));
assert.ok(!turnedOff.includes('xref-lookup'));

// Folded by default, with the count and the chosen names in the summary;
// a selected skill that is gone opens the list.
const isOpen = (markup: string) => /<details[^>]*\sopen/.test(markup);
assert.ok(!isOpen(off));
const chosen = render({ selected: ['a', 'b'] });
assert.ok(!isOpen(chosen));
assert.ok(chosen.includes('teamPage.skills.summary'));
assert.ok(/<summary>.*namecard-lookup, xref-lookup.*<\/summary>/.test(chosen));
assert.ok(isOpen(gone));

// Toggling adds a skill at the end and removes it again.
assert.deepEqual(toggleSkillId(['a'], 'b'), ['a', 'b']);
assert.deepEqual(toggleSkillId(['a', 'b'], 'a'), ['b']);

console.log('MemberSkills tests passed');
