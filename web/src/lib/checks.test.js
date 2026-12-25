import { expect, test } from 'bun:test';
import { checkState, daysLeft, milliseconds, timeline, uptimePercent } from './checks.js';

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

test('the past of a check', () => {
	const history = { now: 6_010, step: 120 };
	const points = [
		[5_760, 0, 2, null, null],
		[5_880, 1, 2, 10, null],
		[6_000, 2, 2, 12, 0.5],
		// Older than the first bar.
		[0, 2, 2, 5, 0]
	];
	const { bars, uptime } = timeline(history, points);
	expect(bars.length).toBe(30);
	expect(bars.at(-1)).toEqual({ time: 6_000, status: 'ok', words: 'answered, 12 ms' });
	expect(bars.slice(-4).map((b) => b.status)).toEqual(['off', 'crit', 'warn', 'ok']);
	expect(uptime).toBe(62.5);
	expect(timeline(history, [[6_000, 1, 1, 9, 40]]).bars.at(-1).words).toBe('40% of pings lost, 9.0 ms');
	expect(timeline(history).uptime).toBe(null);
	expect([uptimePercent(100), uptimePercent(99.999), uptimePercent(null)]).toEqual(['100%', '99.99%', '–']);
});
