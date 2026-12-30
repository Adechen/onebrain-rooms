/**
 * Lets only the newest request for the current key apply its result. Start
 * one with `begin(key)`; the returned check is false once a newer request
 * began or the current key (such as the open chat) changed.
 */
export const createLatestRequest = <K>(currentKey: () => K) => {
  let seq = 0;
  return {
    begin(key: K): () => boolean {
      const mine = ++seq;
      return () => seq === mine && currentKey() === key;
    },
  };
};

/**
 * Keeps an older answer from replacing a newer one. Unlike
 * `createLatestRequest`, an answer still counts while a newer request is only
 * under way, so frequent refreshes cannot keep a list from ever updating.
 */
export const createOrderedAnswers = () => {
  let asked = 0;
  let applied = 0;
  return {
    /** Ask `isStale` when the answer arrives; call `applied` when using it. */
    begin(): { isStale: () => boolean; applied: () => void } {
      const mine = ++asked;
      return {
        isStale: () => mine <= applied,
        applied: () => {
          applied = Math.max(applied, mine);
        },
      };
    },
    /** Drop the answers to everything asked so far. */
    invalidate: () => {
      applied = asked;
    },
  };
};
