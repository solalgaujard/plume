import { expect, it } from 'vitest';
import { meeting } from '../src/pill/meeting';

const words = (text: string) => text.split(' ');

it('finds the last neighbours that two versions of a text share', () => {
  expect(meeting(words('on se voit'), words('on se voit demain'))).toEqual([2, 2]);
  // The window moved on, and the end was heard better.
  expect(meeting(words('on se voit demain à la garde'), words('voit demain à la gare, vers midi'))).toEqual([5, 3]);
  expect(meeting([], words('on se voit'))).toBeNull();
  expect(meeting(words('un deux'), words('trois quatre'))).toBeNull();
});
