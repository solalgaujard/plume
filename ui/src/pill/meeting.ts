const bare = (word: string) => word.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');

/** Where two versions of a text meet: the place, in each, of the last pair of neighbours they share. */
export function meeting(before: string[], after: string[]): [number, number] | null {
  const pair = (words: string[], i: number) => `${bare(words[i - 1]!)} ${bare(words[i]!)}`;
  for (let i = before.length - 1; i > 0; i--) {
    for (let j = after.length - 1; j > 0; j--) if (pair(before, i) === pair(after, j)) return [i, j];
  }
  return null;
}
