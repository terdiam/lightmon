import { expect, test } from 'bun:test';
import { align } from './align.js';

test('slow and fast lines share an axis without breaking each other', () => {
	const fast = [[0, 1], [10, 2], [20, 3], [60, 4]];
	const slow = [[5, 7], [65, 8], [125, 9]];
	expect(align([fast, slow], 10)).toEqual([
		[0, 5, 10, 20, 30, 60, 65, 125],
		[1, undefined, 2, 3, null, 4, undefined, undefined],
		[undefined, 7, undefined, undefined, undefined, undefined, 8, 9]
	]);
	expect(align([[]], 10)).toEqual([[], []]);
});
