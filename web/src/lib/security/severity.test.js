import { expect, test } from 'bun:test';
import { fail2ban, open, release, version } from './severity.js';

test('names of releases and versions read well', () => {
	expect(release('Red Hat:enterprise_linux:9')).toBe('Red Hat 9');
	expect(release('Ubuntu:24.04:LTS')).toBe('Ubuntu 24.04 LTS');
	expect(version('0:1.43.0-5.el9')).toBe('1.43.0-5.el9');
	expect(version('10:1.2-3')).toBe('10:1.2-3');
	expect(version(null)).toBe('');
});

test('an agent that says nothing is not the same as no fail2ban', () => {
	expect(fail2ban({ security: false, fail2ban: null })).toBe(null);
	expect(fail2ban({ security: true, fail2ban: null }).label).toBe('Not installed');
	expect(fail2ban({ security: true, fail2ban: { running: false, jails: [] } }).status).toBe('crit');
	expect(open(null)).toEqual([]);
});
