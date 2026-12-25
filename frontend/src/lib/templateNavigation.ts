import type { ChatTeamPreset } from '../../../shared/types';

/** Ask the app to open the new-group sheet with a template already picked. */
export const NEW_GROUP_FROM_TEMPLATE_EVENT = 'onebrain:new-group-from-template';
/** Ask the app to open the template page, where a pending draft waits. */
export const OPEN_TEMPLATE_DRAFT_EVENT = 'onebrain:open-template-draft';

const DRAFT_KEY = 'onebrain:pending-template-draft';

export function openNewGroupFromTemplate(templateId: string): void {
  window.dispatchEvent(new CustomEvent<string>(NEW_GROUP_FROM_TEMPLATE_EVENT, { detail: templateId }));
}

/**
 * Hand a template draft to the template editor. It is stored first, so the
 * page picks it up whether it is already open or mounts because of the event.
 */
export function openTemplateDraft(draft: ChatTeamPreset): void {
  try {
    window.sessionStorage.setItem(DRAFT_KEY, JSON.stringify(draft));
  } catch {
    return;
  }
  window.dispatchEvent(new Event(OPEN_TEMPLATE_DRAFT_EVENT));
}

/** The pending draft, removed so it opens only once. */
export function takeTemplateDraft(): ChatTeamPreset | null {
  try {
    const raw = window.sessionStorage.getItem(DRAFT_KEY);
    window.sessionStorage.removeItem(DRAFT_KEY);
    if (!raw) return null;
    const draft = JSON.parse(raw) as ChatTeamPreset;
    return draft && Array.isArray(draft.members) ? draft : null;
  } catch {
    return null;
  }
}
