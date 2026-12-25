import type { ChatMemberPreset, ChatTeamPreset } from '../../../shared/types';

export type TemplateRuntime = { runner: string; ready: boolean };
type TemplateMember = Pick<ChatMemberPreset, 'id' | 'runner_type'> & { enabled?: boolean };

/** Members a group made from the template gets: disabled ones are skipped. */
export const activeTemplateMembers = <T extends { enabled?: boolean }>(members: T[]): T[] =>
  members.filter(member => member.enabled !== false);

/**
 * The AI each enabled template member runs on. A choice already made is kept
 * while that AI is still ready; otherwise the template's own AI when it is
 * installed and signed in, else the first one that is. Members with no usable
 * AI are left out.
 */
export const defaultTemplateRunners = (
  members: TemplateMember[],
  runtimes: TemplateRuntime[],
  current: Record<string, string> = {},
): Record<string, string> => {
  const ready = runtimes.filter(runtime => runtime.ready).map(runtime => runtime.runner);
  const choices: Record<string, string> = {};
  for (const member of activeTemplateMembers(members)) {
    const picked = current[member.id];
    const wanted = member.runner_type?.trim() ?? '';
    const runner = picked && ready.includes(picked) ? picked : ready.includes(wanted) ? wanted : ready[0];
    if (runner) choices[member.id] = runner;
  }
  return choices;
};

/** Same choices, so a refill does not re-render for nothing. */
export const sameRunners = (left: Record<string, string>, right: Record<string, string>): boolean => {
  const keys = Object.keys(left);
  return keys.length === Object.keys(right).length && keys.every(key => left[key] === right[key]);
};

/**
 * An editable custom copy of a template: new ids for it and its members, the
 * lead kept on the same member, nothing marked built-in.
 */
export const copyAsCustomTemplate = (
  template: ChatTeamPreset,
  nameSuffix: string,
  newId: () => string,
): ChatTeamPreset => {
  const ids = new Map(template.members.map((member) => [member.id, newId()]));
  return {
    ...template,
    id: newId(),
    name: template.name + nameSuffix,
    is_builtin: false,
    enabled: true,
    members: template.members.map((member) => ({
      ...member,
      id: ids.get(member.id) ?? newId(),
      is_builtin: false,
    })),
    lead_member_id: template.lead_member_id
      ? (ids.get(template.lead_member_id) ?? null)
      : null,
  };
};
