<script>
	// A Kubernetes cluster: nodes, workloads, pods and volume claims.
	import { bytes, percent } from '#lib/format.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Card from '#lib/ui/Card.svelte';
	import Chart from '#lib/ui/Chart.svelte';
	import Table from '#lib/ui/Table.svelte';

	/** `state` is the answer of `host_state`; `metrics` that of `metrics`. */
	let { state, metrics } = $props();

	let cluster = $derived(state.kubernetes.data);

	const NODE = { ok: 'Ready', warn: 'Under pressure', crit: 'Not ready' };
	const WORKLOAD = { ok: 'Complete', warn: 'Pods missing', crit: 'No pods ready', off: 'Scaled to zero' };
	const POD = { ok: 'Running', warn: 'Warning', crit: 'Failing', off: 'Not running' };
	const CLAIM = { ok: 'Bound', crit: 'Lost', off: 'Not in use' };
	const share = (part, all) => (all ? (part / all) * 100 : null);
	const cores = (n) => `${+n.toFixed(2)}`;
	const age = (ms) => {
		const minutes = Math.max(0, (Date.now() - ms) / 60_000);
		return minutes < 60 ? `${Math.floor(minutes)} min` : minutes < 2880 ? `${Math.floor(minutes / 60)} h` : `${Math.floor(minutes / 1440)} days`;
	};

	const NODES = [
		{ label: 'Node', value: (r) => r.name },
		{ label: 'State', value: (r) => NODE[r.status], filter: true },
		{ label: 'Detail', value: (r) => r.detail },
		{ label: 'Role', value: (r) => r.roles || 'worker', filter: true },
		{ label: 'Pods', value: (r) => r.pods },
		{ label: 'CPU requested', value: (r) => share(r.cpu_requested, r.cpu) },
		{ label: 'Memory requested', value: (r) => share(r.memory_requested_bytes, r.memory_bytes) },
		{ label: 'Version', value: (r) => r.version }
	];
	const WORKLOADS = [
		{ label: 'Workload', value: (r) => r.name },
		{ label: 'Namespace', value: (r) => r.namespace, filter: true },
		{ label: 'Kind', value: (r) => r.kind, filter: true },
		{ label: 'State', value: (r) => WORKLOAD[r.status], filter: true },
		{ label: 'Ready', value: (r) => r.ready }
	];
	const PODS = [
		{ label: 'Pod', value: (r) => r.name },
		{ label: 'Namespace', value: (r) => r.namespace, filter: true },
		{ label: 'State', value: (r) => POD[r.status], filter: true },
		{ label: 'Detail', value: (r) => r.detail },
		{ label: 'Restarts', value: (r) => r.restarts },
		{ label: 'Node', value: (r) => r.node, filter: true },
		{ label: 'Age', value: (r) => -r.since_ms }
	];
	const CLAIMS = [
		{ label: 'Claim', value: (r) => r.name },
		{ label: 'Namespace', value: (r) => r.namespace, filter: true },
		{ label: 'State', value: (r) => CLAIM[r.status], filter: true },
		{ label: 'Size', value: (r) => r.size_bytes },
		{ label: 'Class', value: (r) => r.class, filter: true }
	];
	const lines = (name) =>
		metrics.series.filter((s) => s.name === name).slice(0, 8).map((s) => ({ label: Object.values(s.labels)[0], points: s.points }));
</script>

<Card title="Nodes" icon="cluster">
	<Table label="Nodes" columns={NODES} rows={cluster.nodes}>
		{#snippet row(n)}
			<td class="cell font-medium">{n.name}</td>
			<td class="cell"><Badge status={n.status} label={NODE[n.status]} /></td>
			<td class="cell">{n.detail}</td>
			<td class="cell">{n.roles || 'worker'}</td>
			<td class="cell tabular-nums">{n.pods}</td>
			<td class="cell tabular-nums">{percent(share(n.cpu_requested, n.cpu))} of {cores(n.cpu)} cores</td>
			<td class="cell tabular-nums">{percent(share(n.memory_requested_bytes, n.memory_bytes))} of {bytes(n.memory_bytes)}</td>
			<td class="cell">{n.version}</td>
		{/snippet}
	</Table>
</Card>
<Card title="Workloads" icon="service">
	<Table label="Workloads" columns={WORKLOADS} rows={cluster.workloads}>
		{#snippet row(w)}
			<td class="cell font-medium">{w.name}</td>
			<td class="cell">{w.namespace}</td>
			<td class="cell">{w.kind}</td>
			<td class="cell"><Badge status={w.status} label={WORKLOAD[w.status]} /></td>
			<td class="cell tabular-nums">{w.ready} of {w.wanted}</td>
		{/snippet}
	</Table>
</Card>
<Card title="Pods" icon="container">
	{#if cluster.pods_total > cluster.pods.length}
		<p class="mb-3 text-sm text-muted">{cluster.pods.length} of {cluster.pods_total} pods, those with problems first.</p>
	{/if}
	<Table label="Pods" columns={PODS} rows={cluster.pods}>
		{#snippet row(p)}
			<td class="cell max-w-80 truncate font-medium" title={p.name}>{p.name}</td>
			<td class="cell">{p.namespace}</td>
			<td class="cell"><Badge status={p.status} label={POD[p.status]} /></td>
			<td class="cell max-w-64 truncate" title={p.detail}>{p.detail}</td>
			<td class="cell tabular-nums">{p.restarts}</td>
			<td class="cell">{p.node || '–'}</td>
			<td class="cell tabular-nums">{age(p.since_ms)}</td>
		{/snippet}
	</Table>
</Card>
{#if cluster.claims.length}
	<Card title="Volume claims" icon="disk">
		<Table label="Volume claims" columns={CLAIMS} rows={cluster.claims}>
			{#snippet row(c)}
				<td class="cell font-medium">{c.name}</td>
				<td class="cell">{c.namespace}</td>
				<td class="cell"><Badge status={c.status} label={CLAIM[c.status]} /></td>
				<td class="cell tabular-nums">{bytes(c.size_bytes)}</td>
				<td class="cell">{c.class || '–'}</td>
			{/snippet}
		</Table>
	</Card>
{/if}
<div class="grid gap-4 lg:grid-cols-2">
	<Chart title="CPU requested" subtitle="Share of each node that pods asked for" step={metrics.step} format={percent} lines={lines('kube_cpu_requested_percent')} />
	<Chart title="Memory requested" subtitle="Share of each node that pods asked for" step={metrics.step} format={percent} lines={lines('kube_memory_requested_percent')} />
</div>
