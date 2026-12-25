<script>
	import { page } from '$app/state';
	import { bytes, percent, rate, uptime, when } from '#lib/format.js';
	import { milliseconds } from '#lib/checks.js';
	import AlertList from '#lib/alerts/AlertList.svelte';
	import { firing } from '#lib/alerts/store.svelte.js';
	import Containers from '#lib/host/Containers.svelte';
	import Hardware from '#lib/host/Hardware.svelte';
	import Kubernetes from '#lib/host/Kubernetes.svelte';
	import Overview from '#lib/host/Overview.svelte';
	import Metrics from '#lib/host/Metrics.svelte';
	import Security from '#lib/host/Security.svelte';
	import Services from '#lib/host/Services.svelte';
	import Web from '#lib/host/Web.svelte';
	import { call } from '#lib/session.svelte.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Facts from '#lib/ui/Facts.svelte';
	import Icon from '#lib/ui/Icon.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import Segmented from '#lib/ui/Segmented.svelte';
	import { hostStatus } from '#lib/ui/status.js';

	const RANGES = ['1h', '24h', '7d', '30d', '1y'];
	/** What each tab charts. */
	const TABS = {
		metrics: {
			label: 'Metrics',
			names: [
				'cpu_percent', 'load_1', 'load_5', 'load_15', 'memory_used_bytes', 'swap_used_bytes', 'zfs_arc_bytes',
				'pressure_cpu_percent', 'pressure_memory_percent', 'pressure_io_percent',
				'disk_used_bytes', 'disk_total_bytes', 'disk_inodes_percent',
				'net_rx_bytes_per_second', 'net_tx_bytes_per_second',
				'disk_io_read_bytes_per_second', 'disk_io_write_bytes_per_second', 'disk_io_latency_ms', 'server_latency_ms'
			]
		},
		hardware: { label: 'Hardware', names: ['sensor_celsius', 'disk_celsius', 'fan_rpm', 'gpu_percent'] },
		services: { label: 'Services', names: ['processes', 'processes_zombie', 'oom_kills'] },
		containers: {
			label: 'Containers',
			names: ['container_cpu_percent', 'container_memory_bytes', 'container_net_rx_bytes_per_second', 'container_net_tx_bytes_per_second']
		},
		web: {
			label: 'Web and checks',
			names: [
				'nginx_requests_per_second', 'nginx_connections', 'caddy_requests_per_second', 'caddy_errors_per_second', 'caddy_latency_ms',
				'php_fpm_requests_per_second', 'php_fpm_active', 'php_fpm_queue', 'check_ms', 'check_loss_percent', 'http_answers_per_second'
			]
		},
		security: { label: 'Security', names: ['vulnerabilities_critical', 'vulnerabilities_high', 'vulnerabilities_exploited'] },
		kubernetes: { label: 'Kubernetes', names: ['kube_cpu_requested_percent', 'kube_memory_requested_percent'] }
	};

	let tab = $state(['#security', '#web'].includes(page.url.hash) ? page.url.hash.slice(1) : 'metrics');
	let range = $state('1h');
	let metrics = $state(null);
	let state = $state({});
	let host = $state(null);
	let error = $state('');
	let id = $derived(Number(page.params.id));

	async function load(host_id, at, selected) {
		try {
			const [hosts, latest, history, checked] = await Promise.all([
				call('hosts'),
				call('host_state', { host_id }),
				call('metrics', { host_id, names: TABS[at].names, range: selected }),
				at === 'web' ? call('check_history', { host_id, range: selected }) : null
			]);
			if (selected !== range || at !== tab || host_id !== id) return; // a slower, older answer
			host = hosts.find((h) => h.id === host_id) ?? null;
			state = latest;
			// The agent of a cluster reports the cluster, and nothing of its machine.
			if (latest.kubernetes) tab = 'kubernetes';
			else if (tab === 'kubernetes') tab = 'metrics';
			metrics = { tab: at, checked, ...history };
			error = '';
		} catch (e) {
			error = e.message;
		}
	}

	$effect(() => {
		const [host, at, selected] = [id, tab, range];
		load(host, at, selected);
		const timer = setInterval(() => load(host, at, selected), selected === '1h' ? 10_000 : 60_000);
		return () => clearInterval(timer);
	});

	let cluster = $derived(state.kubernetes?.data);
	const top = (field, max, text) =>
		(state.processes?.data.top ?? []).toSorted((a, b) => b[field] - a[field]).slice(0, 5)
			.map((p) => ({ key: p.pid, label: `${p.name} (${p.pid})`, value: p[field], max, text: text(p[field]) }));
	let tops = $derived([
		// 100% is one busy thread.
		['Top processes by CPU', top('cpu_percent', 100 * (state.inventory?.data.cores ?? 1), percent)],
		['Top processes by memory', top('memory_bytes', host?.memory_total, bytes)]
	]);
	const failing = (list) => list.filter((x) => x.status === 'crit' || x.status === 'warn').length;
	const summary = (list, total = list.length) => (failing(list) ? `${total}, ${failing(list)} with problems` : `${total}`);
	let facts = $derived(cluster ? [
		['cluster', 'Nodes', summary(cluster.nodes)],
		['service', 'Workloads', summary(cluster.workloads)],
		['container', 'Pods', summary(cluster.pods, cluster.pods_total)],
		['disk', 'Volume claims', summary(cluster.claims)],
		['clock', 'Version', cluster.version]
	] : [
		['clock', 'Uptime', host?.online ? uptime(host.uptime) : '–'],
		['gauge', 'Load (1 min)', host?.online && host.load != null ? `${host.load.toFixed(2)}${state.inventory ? ` on ${state.inventory.data.cores} threads` : ''}` : '–'],
		['network', 'Latency to lightmon', host?.online ? milliseconds(host.latency_ms) : '–'],
		['memory', 'Memory', bytes(host?.memory_total)],
		['download', 'Received', rate(host?.net_rx)],
		['upload', 'Sent', rate(host?.net_tx)]
	]);
</script>

<PageHeader title={host?.name ?? 'Host'} subtitle={cluster ? `Kubernetes cluster ${cluster.version}` : host ? `${host.os}, kernel ${host.kernel}` : undefined}>
	{#if host}
		<a class="btn" href="/logs?host={host.id}"><Icon name="logs" size={16} />Logs</a>
		<Badge status={hostStatus(host)} />
	{/if}
</PageHeader>
<p class="text-danger" role="alert">{error}</p>

{#if host}
	{#if !host.online}<p class="card">Offline. Last data {when(host.last_seen)}. History stays available.</p>{/if}
	<AlertList list={firing().filter((a) => a.host_id === id)} host limit={3} />
	<Facts items={facts} />
	<div class="flex flex-wrap items-center justify-between gap-2">
		{#if !cluster}<Segmented label="Section" options={Object.entries(TABS).filter(([key]) => key !== 'kubernetes').map(([key, t]) => [key, t.label])} bind:value={tab} />{/if}
		{#if tab !== 'security'}<Segmented label="Time range" options={RANGES} bind:value={range} />{/if}
	</div>
	{#if metrics?.tab === tab}
		{#key tab}
			<div class="enter space-y-4">
				{#if tab === 'hardware'}
					<Hardware {state} {metrics} />
				{:else if tab === 'services'}
					<Services {state} {metrics} />
				{:else if tab === 'containers'}
					<Containers {state} {metrics} />
				{:else if tab === 'kubernetes' && cluster}
					<Kubernetes {state} {metrics} />
				{:else if tab === 'security'}
					<Security hostId={id} />
				{:else if tab === 'web'}
					<Web {state} {metrics} />
				{:else if metrics.series.length === 0}
					<p class="card text-muted">No data in this time range.</p>
				{:else}
					{#if host.online}<Overview hostId={id} {tops} />{/if}
					<Metrics {metrics} />
				{/if}
			</div>
		{/key}
	{:else}
		<p class="text-muted" role="status">Loading…</p>
	{/if}
{/if}
