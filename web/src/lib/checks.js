// How an address check is shown, on its own page and on a host's.
export const KINDS = { http: 'HTTP', tcp: 'TCP port', ping: 'Ping' };
/** `online`: undefined where the host is known to send data. */
export function checkState({ status, certificate_days: days, detail }, online = true) {
	if (!online) return ['off', 'Host offline'];
	if (!status) return ['off', 'Waiting'];
	if (status === 'warn') return ['warn', days != null && days < 14 ? 'Certificate ends soon' : 'Loses pings'];
	return [status, { ok: 'Answers', crit: 'Failing', off: 'Not checked' }[status] ?? detail];
}
const SLOTS = 30;
/** What happened in one bar: `[status, words]`. Below 1% a lost ping is no news. */
function outcome([, good, tried, ms, loss] = []) {
	if (!tried) return ['off', 'no data'];
	const time = ms == null ? '' : `, ${milliseconds(ms)}`;
	if (!good) return ['crit', 'failed'];
	if (good < tried) return ['warn', `${tried - good} of ${tried} failed${time}`];
	return loss >= 1 ? ['warn', `${loss.toFixed(0)}% of pings lost${time}`] : ['ok', `answered${time}`];
}
/** The bars of one check, oldest first, and how much of the time it answered. `history`: answer of `check_history`. */
export function timeline({ now, step }, points = []) {
	const end = Math.floor(now / step) * step;
	const at = new Map(points.map((p) => [p[0], p]));
	const bars = Array.from({ length: SLOTS }, (_, i) => {
		const time = end - (SLOTS - 1 - i) * step;
		const [status, words] = outcome(at.get(time));
		return { time, status, words };
	});
	const sum = (i) => points.reduce((total, p) => total + (p[i] ?? 0), 0);
	return { bars, now, uptime: sum(2) ? (sum(1) / sum(2)) * 100 : null };
}
/** Never rounds a failure away: 99.99% is not 100%. */
export const uptimePercent = (v) => (v == null ? '–' : v === 100 ? '100%' : `${(Math.floor(v * 100) / 100).toFixed(2)}%`);
export const milliseconds = (v) => (v == null ? '–' : `${v.toFixed(v < 10 ? 1 : 0)} ms`);
export const daysLeft = (n) => (n == null ? '–' : n < 0 ? `ended ${Math.ceil(-n)} days ago` : `${Math.floor(n)} days left`);
