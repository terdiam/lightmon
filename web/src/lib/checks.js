// How an address check is shown, on its own page and on a host's.
export const KINDS = { http: 'HTTP', tcp: 'TCP port', ping: 'Ping' };
/** `online`: undefined where the host is known to send data. */
export function checkState({ status, certificate_days: days, detail }, online = true) {
	if (!online) return ['off', 'Host offline'];
	if (!status) return ['off', 'Waiting'];
	if (status === 'warn') return ['warn', days != null && days < 14 ? 'Certificate ends soon' : 'Loses pings'];
	return [status, { ok: 'Answers', crit: 'Failing', off: 'Not checked' }[status] ?? detail];
}
export const milliseconds = (v) => (v == null ? '–' : `${v.toFixed(v < 10 ? 1 : 0)} ms`);
export const daysLeft = (n) => (n == null ? '–' : n < 0 ? `ended ${Math.ceil(-n)} days ago` : `${Math.floor(n)} days left`);
