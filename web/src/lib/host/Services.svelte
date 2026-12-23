<script>
	// systemd services, listening ports and the busiest processes.
	import { bytes, percent } from '#lib/format.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Card from '#lib/ui/Card.svelte';
	import Chart from '#lib/ui/Chart.svelte';
	import Table from '#lib/ui/Table.svelte';
	import { SERVICE } from '#lib/ui/status.js';

	/** `state` is the answer of `host_state`; `metrics` that of `metrics`. */
	let { state, metrics } = $props();

	let services = $derived(state.services?.data ?? []);
	let ports = $derived(state.ports?.data ?? []);
	let processes = $derived(state.processes?.data);

	const SERVICES = [
		{ label: 'Service', value: (r) => r.name },
		{ label: 'State', value: (r) => SERVICE[r.status], filter: true },
		{ label: 'systemd', value: (r) => `${r.active} (${r.sub})` },
		{ label: 'At boot', value: (r) => (r.enabled ? 'Yes' : 'No'), filter: true },
		{ label: 'Restarts', value: (r) => r.restarts },
		{ label: 'CPU', value: (r) => r.cpu_percent },
		{ label: 'Memory', value: (r) => r.memory_bytes },
		{ label: 'Description', value: (r) => r.description }
	];
	const PORTS = [
		{ label: 'Port', value: (r) => r.port },
		{ label: 'Protocol', value: (r) => r.protocol, filter: true },
		{ label: 'Address', value: (r) => r.address },
		{ label: 'Program', value: (r) => r.process },
		{ label: 'User', value: (r) => r.user },
		{ label: 'Reachable from', value: (r) => reach(r), filter: true }
	];
	const PROCESSES = [
		{ label: 'PID', value: (r) => r.pid },
		{ label: 'Name', value: (r) => r.name },
		{ label: 'User', value: (r) => r.user, filter: true },
		{ label: 'CPU', value: (r) => r.cpu_percent },
		{ label: 'Memory', value: (r) => r.memory_bytes },
		{ label: 'Command', value: (r) => r.command }
	];
	const reach = (port) => (port.public ? 'Other machines' : 'This host only');
	const line = (name, label) => ({ label, points: metrics.series.find((s) => s.name === name)?.points ?? [] });
</script>

{#if services.length}
	<Card title="Services" icon="service">
		<Table label="Services" columns={SERVICES} rows={services}>
			{#snippet row(s)}
				<td class="cell font-medium">{s.name}</td>
				<td class="cell"><Badge status={s.status} label={SERVICE[s.status]} /></td>
				<td class="cell">{s.active} ({s.sub})</td>
				<td class="cell">{s.enabled ? 'Yes' : 'No'}</td>
				<td class="cell tabular-nums">{s.restarts}</td>
				<td class="cell tabular-nums">{percent(s.cpu_percent)}</td>
				<td class="cell tabular-nums">{bytes(s.memory_bytes)}</td>
				<td class="cell max-w-80 truncate text-muted" title={s.description}>{s.description}</td>
			{/snippet}
		</Table>
	</Card>
{:else}
	<p class="card text-muted">This host reports no systemd services.</p>
{/if}

{#if ports.length}
	<Card title="Listening ports" icon="network">
		<Table label="Ports" columns={PORTS} rows={ports}>
			{#snippet row(p)}
				<td class="cell font-medium tabular-nums">{p.port}</td>
				<td class="cell">{p.protocol}</td>
				<td class="cell tabular-nums">{p.address}</td>
				<td class="cell">{p.process || 'Unknown'}</td>
				<td class="cell">{p.user}</td>
				<td class="cell">{reach(p)}</td>
			{/snippet}
		</Table>
	</Card>
{/if}

{#if processes}
	<div class="grid gap-4 lg:grid-cols-2">
		<Chart title="Processes" subtitle="Running, and zombies nobody waited for" step={metrics.step} format={(v) => v?.toFixed(0) ?? '–'} lines={[line('processes', 'All'), line('processes_zombie', 'Zombies')]} />
		<Chart title="Killed for lack of memory" subtitle="Processes the kernel ended" step={metrics.step} format={(v) => v?.toFixed(0) ?? '–'} lines={[line('oom_kills', 'Kills')]} />
	</div>
	<Card title="Busiest processes" icon="cpu">
		<Table label="Processes" columns={PROCESSES} rows={processes.top} sort={{ key: 'CPU', down: true }}>
			{#snippet row(p)}
				<td class="cell tabular-nums">{p.pid}</td>
				<td class="cell font-medium">{p.name}</td>
				<td class="cell">{p.user}</td>
				<td class="cell tabular-nums">{percent(p.cpu_percent)}</td>
				<td class="cell tabular-nums">{bytes(p.memory_bytes)}</td>
				<td class="cell max-w-md truncate text-muted" title={p.command}>{p.command}</td>
			{/snippet}
		</Table>
	</Card>
{/if}
