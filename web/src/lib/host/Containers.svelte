<script>
	// Containers of Docker, Podman and Kubernetes.
	import { bytes, percent, rate } from '#lib/format.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Card from '#lib/ui/Card.svelte';
	import Chart from '#lib/ui/Chart.svelte';
	import Table from '#lib/ui/Table.svelte';
	import { CONTAINER } from '#lib/ui/status.js';

	/** `state` is the answer of `host_state`; `metrics` that of `metrics`. */
	let { state, metrics } = $props();

	let containers = $derived(state.containers?.data ?? []);

	const COLUMNS = [
		{ label: 'Container', value: (r) => r.name },
		{ label: 'State', value: (r) => CONTAINER[r.status], filter: true },
		{ label: 'Detail', value: (r) => r.detail },
		{ label: 'Image', value: (r) => r.image },
		{ label: 'Engine', value: (r) => r.runtime, filter: true },
		{ label: 'CPU', value: (r) => r.cpu_percent },
		{ label: 'Memory', value: (r) => r.memory_bytes },
		{ label: 'Restarts', value: (r) => r.restarts }
	];
	const CHARTS = [
		['container_cpu_percent', 'Container CPU usage', '100% is one full core', percent],
		['container_memory_bytes', 'Container memory usage', 'Without cache that can be dropped', bytes],
		['container_net_rx_bytes_per_second', 'Container network received', 'Traffic per second', rate],
		['container_net_tx_bytes_per_second', 'Container network sent', 'Traffic per second', rate]
	];
	/** The eight containers that use the most; more lines cannot be told apart. */
	const lines = (name) =>
		metrics.series
			.filter((s) => s.name === name)
			.map((s) => ({ label: s.labels.container, points: s.points, last: s.points.at(-1)?.[1] ?? 0 }))
			.sort((a, b) => b.last - a.last)
			.slice(0, 8);
	// Kubernetes reports no traffic per container.
	let charts = $derived(CHARTS.map((c) => [...c, lines(c[0])]).filter((c) => c[4].length));
</script>

{#if containers.length}
	<div class="grid gap-4 lg:grid-cols-2">
		{#each charts as [name, title, subtitle, format, shown] (name)}
			<Chart {title} {subtitle} step={metrics.step} {format} lines={shown} />
		{/each}
	</div>
	<Card title="Containers" icon="container">
		<Table label="Containers" columns={COLUMNS} rows={containers}>
			{#snippet row(c)}
				<td class="cell font-medium">{c.name}</td>
				<td class="cell"><Badge status={c.status} label={CONTAINER[c.status]} /></td>
				<td class="cell">{c.detail}</td>
				<td class="cell max-w-64 truncate" title={c.image}>{c.image}</td>
				<td class="cell">{c.runtime}</td>
				<td class="cell tabular-nums">{percent(c.cpu_percent)}</td>
				<td class="cell tabular-nums">{bytes(c.memory_bytes)}{c.memory_limit_bytes ? ` of ${bytes(c.memory_limit_bytes)}` : ''}</td>
				<td class="cell tabular-nums">{c.restarts}</td>
			{/snippet}
		</Table>
	</Card>
{:else}
	<p class="card text-muted">No containers seen. To watch Docker, add the agent to its group: <code>usermod -aG docker lightmon</code>. Members of that group can take over the host, so this is off by default.</p>
{/if}
