// What a rule can watch: metric, name, unit of the threshold, and a sensible start.
import { bytes, number, percent, rate } from '#lib/format.js';

const okay = (name, group = 'Health') => ({ name, group, unit: '', state: true, above: false, threshold: 1, minutes: 2 });
const share = (name, group, minutes = 5) => ({ name, group, unit: '%', above: true, threshold: 90, minutes, format: percent });

export const METRICS = {
	offline: { name: 'Host sends no data', group: 'Health', unit: '', state: true, above: true, threshold: 0, minutes: 2 },
	service_ok: okay('Service not running'),
	container_ok: okay('Container failing'),
	disk_health_ok: okay('Disk health (S.M.A.R.T.)'),
	array_ok: okay('RAID array degraded'),
	pool_ok: okay('ZFS pool not healthy'),
	sensor_ok: okay('Hardware sensor out of range'),
	check_ok: okay('Address does not answer', 'Web'),
	certificate_days: { name: 'Certificate days left', group: 'Web', unit: 'days', above: false, threshold: 14, minutes: 0 },
	check_ms: { name: 'Response time', group: 'Web', unit: 'ms', above: true, threshold: 2000, minutes: 5 },
	check_loss_percent: { ...share('Pings lost', 'Web'), threshold: 20 },
	server_latency_ms: { name: 'Latency to the lightmon server', group: 'Health', unit: 'ms', above: true, threshold: 500, minutes: 5 },
	caddy_upstream_ok: okay('Caddy upstream down', 'Web'),
	caddy_errors_per_second: { name: 'Caddy errors', group: 'Web', unit: '/s', above: true, threshold: 1, minutes: 5 },
	php_fpm_ok: okay('PHP pool does not answer', 'Web'),
	php_fpm_queue: { name: 'PHP requests waiting', group: 'Web', unit: '', above: true, threshold: 0, minutes: 5 },
	php_fpm_full_per_second: { name: 'PHP process limit reached', group: 'Web', unit: '/s', above: true, threshold: 0, minutes: 0 },
	kube_node_ok: okay('Kubernetes node not ready', 'Kubernetes'),
	kube_workload_ok: { ...okay('Kubernetes workload lacks pods', 'Kubernetes'), minutes: 5 },
	kube_api_ok: okay('Kubernetes API does not answer', 'Kubernetes'),
	kube_pods_failing: { name: 'Failing pods in a namespace', group: 'Kubernetes', unit: '', above: true, threshold: 0, minutes: 2 },
	kube_oom_kills: { name: 'Containers out of memory in the last hour', group: 'Kubernetes', unit: '', above: true, threshold: 0, minutes: 0 },
	kube_cpu_requested_percent: share('CPU requested on a node', 'Kubernetes'),
	kube_memory_requested_percent: share('Memory requested on a node', 'Kubernetes'),
	volume_used_percent: share('Volume claim usage', 'Kubernetes'),
	log_errors_per_minute: { name: 'Errors in the logs', group: 'Logs and security', unit: 'per minute', above: true, threshold: 10, minutes: 5 },
	http_answers_per_second: { name: 'HTTP answers (only where status=5xx)', group: 'Logs and security', unit: '/s', above: true, threshold: 1, minutes: 5 },
	ssh_failed_logins: { name: 'Failed SSH logins in 5 minutes', group: 'Logs and security', unit: '', above: true, threshold: 20, minutes: 0 },
	sudo_commands: { name: 'sudo commands in 5 minutes', group: 'Logs and security', unit: '', above: true, threshold: 50, minutes: 0 },
	vulnerabilities_exploited: { name: 'Vulnerabilities used in attacks', group: 'Logs and security', unit: '', above: true, threshold: 0, minutes: 0 },
	vulnerabilities_critical: { name: 'Critical vulnerabilities with an update', group: 'Logs and security', unit: '', above: true, threshold: 0, minutes: 0 },
	vulnerabilities_high: { name: 'High vulnerabilities with an update', group: 'Logs and security', unit: '', above: true, threshold: 0, minutes: 0 },
	security_check_ok: okay('Security setting to improve', 'Logs and security'),
	fail2ban_ok: { ...okay('fail2ban does not run', 'Logs and security'), minutes: 10 },
	fail2ban_banned: { name: 'Addresses banned by fail2ban', group: 'Logs and security', unit: '', above: true, threshold: 20, minutes: 0 },
	uptime_seconds: { name: 'Uptime', group: 'Health', unit: 'seconds', above: false, threshold: 300, minutes: 0 },
	cpu_percent: share('CPU usage', 'Usage'),
	memory_percent: share('Memory usage', 'Usage', 10),
	disk_percent: share('Disk usage', 'Usage'),
	disk_inodes_percent: share('Inodes used', 'Usage'),
	pool_percent: share('ZFS pool usage', 'Usage'),
	gpu_percent: share('GPU usage', 'Usage', 30),
	load_1: { name: 'Load (1 min)', group: 'Usage', unit: '', above: true, threshold: 8, minutes: 5, format: number },
	container_cpu_percent: { ...share('Container CPU usage', 'Containers'), threshold: 200 },
	container_memory_bytes: { name: 'Container memory', group: 'Containers', unit: 'bytes', above: true, threshold: 1073741824, minutes: 5, format: bytes },
	service_memory_bytes: { name: 'Service memory', group: 'Containers', unit: 'bytes', above: true, threshold: 1073741824, minutes: 5, format: bytes },
	sensor_celsius: { name: 'Temperature', group: 'Hardware', unit: '°C', above: true, threshold: 85, minutes: 5 },
	disk_celsius: { name: 'Disk temperature', group: 'Hardware', unit: '°C', above: true, threshold: 60, minutes: 5 },
	disk_wear_percent: { ...share('Disk wear', 'Hardware', 0) },
	battery_percent: { name: 'Battery charge', group: 'Hardware', unit: '%', above: false, threshold: 20, minutes: 0, format: percent },
	fan_rpm: { name: 'Fan speed', group: 'Hardware', unit: 'rpm', above: false, threshold: 200, minutes: 2 },
	memory_ecc_uncorrected: { name: 'Uncorrected memory errors', group: 'Hardware', unit: '', above: true, threshold: 0, minutes: 0 },
	oom_kills: { name: 'Processes killed for lack of memory', group: 'Usage', unit: '', above: true, threshold: 0, minutes: 0 },
	disk_io_latency_ms: { name: 'Disk latency', group: 'Usage', unit: 'ms', above: true, threshold: 100, minutes: 5 },
	net_rx_bytes_per_second: { name: 'Network received', group: 'Usage', unit: 'bytes/s', above: true, threshold: 104857600, minutes: 5, format: rate },
	net_tx_bytes_per_second: { name: 'Network sent', group: 'Usage', unit: 'bytes/s', above: true, threshold: 104857600, minutes: 5, format: rate },
	ports_listening: { name: 'Listening ports', group: 'Health', unit: '', above: true, threshold: 50, minutes: 0 }
};

const shown = (metric, value) => {
	const { format, unit = '' } = METRICS[metric] ?? {};
	return format ? format(value) : `${+value.toFixed(2)}${unit === '%' ? '%' : unit && ` ${unit}`}`;
};

/** `CPU usage above 90% for 5 minutes` */
export function describe({ metric, above, threshold, for_seconds, labels = {} }) {
	const known = METRICS[metric];
	const wait = for_seconds ? ` for ${for_seconds % 60 ? `${for_seconds} seconds` : `${for_seconds / 60} minutes`}` : '';
	const only = Object.entries(labels).map(([k, v]) => `, ${k} ${v}`).join('');
	return `${known?.name ?? metric}${known?.state ? '' : ` ${above ? 'above' : 'below'} ${shown(metric, threshold)}`}${wait}${only}`;
}

/** The current value of an alert in words, or nothing when it only says yes or no. */
export const current = ({ metric, value }) => (value == null || !metric || METRICS[metric]?.state ? '' : shown(metric, value));
