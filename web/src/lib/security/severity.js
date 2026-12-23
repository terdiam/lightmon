// The server sends the severity of a vulnerability as a number.
export const SEVERITY = [
	{ label: 'Unknown', status: 'off' },
	{ label: 'Low', status: 'off' },
	{ label: 'Medium', status: 'warn' },
	{ label: 'High', status: 'warn' },
	{ label: 'Critical', status: 'crit' }
];

/** Names of the settings the agent looks at. */
export const CHECKS = {
	ssh_root: 'SSH sign-in as root',
	ssh_password: 'SSH sign-in with a password',
	ssh_empty: 'SSH with an empty password',
	firewall: 'Firewall',
	updates: 'Automatic security updates',
	reboot: 'Restart after an update'
};

/** What a status means for one of those settings. */
export const CHECK = { ok: 'Good', warn: 'Improve', crit: 'Dangerous', off: 'Not known' };

/** `checks` of one host that need work. */
export const open = (checks) => (checks ?? []).filter((c) => c.status === 'warn' || c.status === 'crit');

/** `null` where the agent does not say anything about the host's security yet. */
export function fail2ban({ security, fail2ban: found }) {
	if (!security) return null;
	if (!found) return { status: 'off', label: 'Not installed' };
	return found.running ? { status: 'ok', label: 'Running' } : { status: 'crit', label: 'Not running' };
}

/** `Red Hat:enterprise_linux:9` and `Ubuntu:24.04:LTS` as people write them. */
export const release = (name) => name.replace(':enterprise_linux', '').replaceAll(':', ' ');

/** Versions of the Red Hat family start with an epoch, which says nothing when it is 0. */
export const version = (v) => v?.replace(/^0:/, '') ?? '';

export const system = ({ os, version }) => (os ? `${os} ${version}`.trim() : '–');
