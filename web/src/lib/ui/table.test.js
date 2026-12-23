import { expect, test } from 'bun:test';
import { arrange, choices } from './table.js';

const columns = [
	{ label: 'Pod', value: (r) => r.pod },
	{ label: 'State', value: (r) => r.state, filter: true },
	{ label: 'Restarts', value: (r) => r.restarts }
];
const rows = [
	{ pod: 'web-10', state: 'Running', restarts: 2 },
	{ pod: 'web-2', state: 'Pending', restarts: 12 },
	{ pod: 'api-1', state: 'Running', restarts: 0 }
];
const pods = (options) => arrange(rows, columns, options).map((r) => r.pod);

test('search and filter combine', () => {
	expect(pods({ query: ' WEB ', filters: { State: 'Running' } })).toEqual(['web-10']);
	expect(choices(rows, columns[1])).toEqual(['Pending', 'Running']);
});

test('sorting compares numbers as numbers and leaves the input alone', () => {
	expect(pods({ sort: { key: 'Restarts', down: true } })).toEqual(['web-2', 'web-10', 'api-1']);
	expect(pods({ sort: { key: 'Pod', down: false } })).toEqual(['api-1', 'web-2', 'web-10']);
	expect(rows[0].pod).toBe('web-10');
});
