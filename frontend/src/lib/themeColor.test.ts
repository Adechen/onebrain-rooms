import assert from 'node:assert/strict';
import { opaqueBackground } from './themeColor';

type Node = { color: string; parentElement: Node | null };
const node = (color: string, parentElement: Node | null = null): Node => ({ color, parentElement });
const of = (element: unknown) => (element as Node).color;
const pick = (element: Node) => opaqueBackground(element as unknown as Element, of);

// The app's top bar: its own color.
assert.equal(pick(node('rgb(31, 31, 31)')), 'rgb(31, 31, 31)');
// A transparent button on the bar: the bar's color behind it.
const bar = node('rgb(31, 31, 31)', node('rgb(1, 1, 2)'));
assert.equal(pick(node('rgba(0, 0, 0, 0)', node('transparent', bar))), 'rgb(31, 31, 31)');
// Nothing opaque: no color, so the caller falls back to the theme's canvas.
assert.equal(pick(node('rgba(0, 0, 0, 0)')), null);
assert.equal(opaqueBackground(null, of), null);

console.log('themeColor tests passed');
