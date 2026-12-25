import assert from 'node:assert/strict';
import type { ChatTeamPreset } from '../../../shared/types';

// Just enough of a browser for the helpers: session storage and events.
const store = new Map<string, string>();
const target = new EventTarget();
Object.assign(globalThis, {
  window: {
    sessionStorage: {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => void store.set(key, value),
      removeItem: (key: string) => void store.delete(key),
    },
    addEventListener: target.addEventListener.bind(target),
    removeEventListener: target.removeEventListener.bind(target),
    dispatchEvent: target.dispatchEvent.bind(target),
  },
});

const {
  NEW_GROUP_FROM_TEMPLATE_EVENT,
  OPEN_TEMPLATE_DRAFT_EVENT,
  openNewGroupFromTemplate,
  openTemplateDraft,
  takeTemplateDraft,
} = await import('./templateNavigation');

let asked: string | null = null;
target.addEventListener(NEW_GROUP_FROM_TEMPLATE_EVENT, event => {
  asked = (event as CustomEvent<string>).detail;
});
openNewGroupFromTemplate('report_rehearsal_team');
assert.equal(asked, 'report_rehearsal_team');

const draft = { id: '', name: 'Quarterly review', members: [{ id: 'member_1' }] } as unknown as ChatTeamPreset;
let pendingWhenAsked: ChatTeamPreset | null = null;
target.addEventListener(OPEN_TEMPLATE_DRAFT_EVENT, () => {
  pendingWhenAsked = takeTemplateDraft();
});
openTemplateDraft(draft);
assert.deepEqual(pendingWhenAsked, draft, 'the draft is stored before the page is asked to open');
assert.equal(takeTemplateDraft(), null, 'a draft opens only once');

store.set('onebrain:pending-template-draft', '{not json');
assert.equal(takeTemplateDraft(), null, 'a broken draft is dropped');

console.log('templateNavigation tests passed');
