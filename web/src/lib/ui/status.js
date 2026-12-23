// Status is always icon plus word, never colour alone.
export const STATUS = {
	ok: { icon: 'check', label: 'Healthy', text: 'text-good', bar: 'bg-good' },
	warn: { icon: 'warning', label: 'Warning', text: 'text-warn', bar: 'bg-warn' },
	crit: { icon: 'critical', label: 'Critical', text: 'text-danger', bar: 'bg-danger' },
	off: { icon: 'offline', label: 'Offline', text: 'text-muted', bar: 'bg-line' }
};

/** What a status means for a systemd service, and for a container. */
export const SERVICE = { ok: 'Running', warn: 'Stopped', crit: 'Failed', off: 'Not in use' };
export const CONTAINER = { ok: 'Running', warn: 'Stopped with an error', crit: 'Failing', off: 'Stopped' };

/** The worst of open alerts, CPU, memory and the fullest disk; an unreachable host is offline. */
export function hostStatus({ online, alert, cpu, memory_used, memory_total, disk_used, disk_total }) {
	if (!online) return 'off';
	const memory = memory_total ? (memory_used / memory_total) * 100 : 0;
	const disk = disk_total ? (disk_used / disk_total) * 100 : 0;
	const worst = Math.max(cpu ?? 0, memory, disk);
	return alert === 'crit' || worst >= 90 ? 'crit' : alert || worst >= 75 ? 'warn' : 'ok';
}
