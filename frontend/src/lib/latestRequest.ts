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
