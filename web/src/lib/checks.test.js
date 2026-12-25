import { expect, test } from 'bun:test';
import { checkState, daysLeft, milliseconds } from './checks.js';

test('what a check says', () => {
	expect(checkState({ status: 'ok' })).toEqual(['ok', 'Answers']);
	expect(checkState({ status: 'warn', certificate_days: 3 })).toEqual(['warn', 'Certificate ends soon']);
	expect(checkState({ status: 'warn', loss_percent: 20 })).toEqual(['warn', 'Loses pings']);
	expect(checkState({ status: null })).toEqual(['off', 'Waiting']);
	// Its last answer is old news.
	expect(checkState({ status: 'ok' }, false)).toEqual(['off', 'Host offline']);
	expect(milliseconds(null)).toBe('–');
	expect(milliseconds(0.43)).toBe('0.4 ms');
	expect(daysLeft(-0.5)).toBe('ended 1 days ago');
});
