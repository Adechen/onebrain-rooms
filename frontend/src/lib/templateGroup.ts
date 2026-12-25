import type { ChatMemberPreset } from '../../../shared/types';

export type TemplateRuntime = { runner: string; ready: boolean };

/**
 * The AI each template member starts on: the template's own choice when that
 * AI is installed and signed in, otherwise the first one that is. Members
 * with no usable AI are left out.
 */
export const defaultTemplateRunners = (
  members: Pick<ChatMemberPreset, 'id' | 'runner_type'>[],
  runtimes: TemplateRuntime[],
): Record<string, string> => {
  const ready = runtimes.filter(runtime => runtime.ready).map(runtime => runtime.runner);
  const choices: Record<string, string> = {};
  for (const member of members) {
    const wanted = member.runner_type?.trim() ?? '';
    const runner = ready.includes(wanted) ? wanted : ready[0];
    if (runner) choices[member.id] = runner;
  }
  return choices;
};
