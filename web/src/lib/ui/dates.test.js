import { expect, test } from 'bun:test';
import { addDays, addMonths, monthGrid, pageList } from './dates.js';

test('date arithmetic crosses months and clamps', () => {
	expect(addDays('2026-12-31', 1)).toBe('2027-01-01');
	expect(addMonths('2027-01-31', 1)).toBe('2027-02-28');
	expect(addMonths('2026-01-15', -1)).toBe('2025-12-15');
});

test('month grid starts on Monday', () => {
	const weeks = monthGrid('2026-12-23');
	expect(weeks[0]).toEqual([null, '2026-12-01', '2026-12-02', '2026-12-03', '2026-12-04', '2026-12-05', '2026-12-06']);
	expect(weeks.flat().filter(Boolean)).toHaveLength(31);
});

test('page list keeps both ends and marks gaps', () => {
	expect(pageList(1, 1)).toEqual([1]);
	expect(pageList(1, 10)).toEqual([1, 2, null, 10]);
	expect(pageList(4, 10)).toEqual([1, 2, 3, 4, 5, null, 10]);
	expect(pageList(10, 10)).toEqual([1, null, 9, 10]);
});
