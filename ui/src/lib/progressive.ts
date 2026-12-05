import { startTransition, useEffect, useState } from 'react';

/**
 * How many rows of a long list to mount: the first ones at once, so the page is there on the next frame, then all
 * of them right after, as a transition that never holds a frame. Returns Infinity once everything is mounted.
 */
export function useProgressive(first = 60): number {
  const [all, setAll] = useState(false);
  useEffect(() => startTransition(() => setAll(true)), []);
  return all ? Infinity : first;
}
