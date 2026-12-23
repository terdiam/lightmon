import { expect, test } from 'bun:test';
import { hostStatus } from './status.js';

test('a full disk raises the status on its own', () => {
	const host = { online: true, cpu: 5, memory_used: 1, memory_total: 10, disk_total: 100 };
	expect(hostStatus({ ...host, disk_used: 50 })).toBe('ok');
	expect(hostStatus({ ...host, disk_used: 80 })).toBe('warn');
	expect(hostStatus({ ...host, disk_used: 95 })).toBe('crit');
	expect(hostStatus({ ...host, online: false, disk_used: 95 })).toBe('off');
});
