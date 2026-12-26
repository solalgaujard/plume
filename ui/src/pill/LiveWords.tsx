/**
 * The last words heard, on one line. The new ones appear on the right and push the others to the left, where they fade
 * out. What was heard can change along the way: the line slides from the last words that both versions share.
 */
import { useLayoutEffect, useRef } from 'react';
import { meeting } from './meeting';

const ms = (duration: number) => ({ duration, easing: 'cubic-bezier(0.2, 0.8, 0.2, 1)' });

export function LiveWords({ text, still }: { text: string; still: boolean }) {
  const box = useRef<HTMLSpanElement>(null);
  /** The words shown before, each with its distance to the right end. */
  const before = useRef<{ words: string[]; places: number[] }>({ words: [], places: [] });
  const words = text.split(/\s+/).filter(Boolean);

  useLayoutEffect(() => {
    const line = box.current?.firstElementChild as HTMLElement | null;
    if (!box.current || !line) return;
    const spans = [...line.children] as HTMLElement[];
    const places = spans.map((span) => line.offsetWidth - span.offsetLeft);
    box.current.dataset.full = String(line.offsetWidth > box.current.clientWidth);
    const [old, now] = meeting(before.current.words, words) ?? [-1, -1];
    const slide = now < 0 ? 0 : places[now]! - before.current.places[old]!;
    before.current = { words, places };
    if (still) return;
    if (slide > 0) line.animate([{ transform: `translateX(${slide}px)` }, { transform: 'none' }], ms(280));
    for (const span of spans.slice(now + 1)) span.animate([{ opacity: 0 }, { opacity: 1 }], ms(220));
  }, [text, still]);

  if (words.length === 0) return null;
  return (
    <span ref={box} className="pill-words">
      <span className="pill-words-line">
        {words.map((word, i) => <span key={i}>{word}</span>)}
      </span>
    </span>
  );
}
