<script>
	// Sensors, GPUs, disk health, arrays and what the machine is made of.
	import { bytes, celsius, percent, reading, when } from '#lib/format.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Card from '#lib/ui/Card.svelte';
	import Chart from '#lib/ui/Chart.svelte';
	import Meter from '#lib/ui/Meter.svelte';
	import Table from '#lib/ui/Table.svelte';
	import { STATUS } from '#lib/ui/status.js';

	/** `state` is the answer of `host_state`; `metrics` that of `metrics`. */
	let { state, metrics } = $props();

	let sensors = $derived(state.sensors?.data ?? []);
	let disks = $derived(state.disks?.data ?? []);
	let gpus = $derived(state.gpus?.data ?? []);
	let batteries = $derived(state.batteries?.data ?? []);
	let arrays = $derived(state.arrays?.data ?? []);
	let pools = $derived(state.pools?.data ?? []);
	let inventory = $derived(state.inventory?.data);

	const health = { label: 'State', value: (r) => STATUS[r.status].label, filter: true };
	const SENSORS = [
		{ label: 'Sensor', value: (r) => r.name },
		{ label: 'Reading', value: (r) => r.value },
		{ label: 'Limit', value: (r) => r.limit },
		health
	];
	const DISKS = [
		{ label: 'Disk', value: (r) => r.device },
		{ label: 'Model', value: (r) => r.model },
		{ label: 'S.M.A.R.T.', value: (r) => smart(r), filter: true },
		{ label: 'Temperature', value: (r) => r.celsius },
		{ label: 'Wear', value: (r) => r.wear_percent },
		{ label: 'Bad sectors', value: (r) => bad(r) },
		{ label: 'Hours on', value: (r) => r.power_on_hours },
		health
	];
	const smart = (d) => (d.passed == null ? 'Unknown' : d.passed ? 'Passed' : 'Failed');
	const bad = (d) => (d.reallocated ?? 0) + (d.pending ?? 0) + (d.media_errors ?? 0);

	const lines = (name, key) =>
		(metrics?.series ?? []).filter((s) => s.name === name).slice(0, 8).map((s) => ({ label: s.labels[key], points: s.points }));
	let temperatures = $derived([...lines('sensor_celsius', 'sensor'), ...lines('disk_celsius', 'device')].slice(0, 8));
	let fans = $derived(lines('fan_rpm', 'sensor'));
	let gpuUse = $derived(lines('gpu_percent', 'gpu'));

	let facts = $derived(
		inventory
			? [
					['System', [inventory.vendor, inventory.product].filter(Boolean).join(' ')],
					['Board', inventory.board],
					['BIOS', inventory.bios],
					['Serial number', inventory.serial],
					['Processor', `${inventory.cpu || 'Unknown'}, ${inventory.cores} threads`],
					['Memory', bytes(inventory.memory_bytes)],
					...inventory.disks.map((d) => [d.name, `${d.model || (d.rotational ? 'Disk' : 'SSD')}, ${bytes(d.size_bytes)}`]),
					...inventory.interfaces.map((i) => [i.name, `${i.mac}, ${i.up ? (i.speed_mbps ? `${i.speed_mbps} Mbit/s` : 'up') : 'down'}`])
				].filter(([, value]) => value)
			: []
	);
	let empty = $derived(!sensors.length && !disks.length && !gpus.length && !batteries.length && !arrays.length && !pools.length);
</script>

{#if empty}
	<p class="card text-muted">This host reports no sensors, disk health, GPU or RAID. Virtual machines usually have none. On a physical server, enable the lightmon-probe timer to read disk health.</p>
{/if}

<div class="grid gap-4 lg:grid-cols-2">
	{#if temperatures.length}
		<Chart title="Temperatures" step={metrics.step} format={celsius} lines={temperatures} />
	{/if}
	{#if fans.length}
		<Chart title="Fan speed" step={metrics.step} format={(v) => reading(v, 'rpm')} lines={fans} />
	{/if}
	{#if gpuUse.length}
		<Chart title="GPU usage" step={metrics.step} format={percent} max={100} lines={gpuUse} />
	{/if}
	{#each gpus as gpu (gpu.name)}
		<Card title={gpu.name} icon="gpu">
			<div class="space-y-3">
				<Meter label="Usage" value={gpu.usage_percent} />
				{#if gpu.memory_total_bytes}
					<Meter label="Memory" value={gpu.memory_used_bytes} max={gpu.memory_total_bytes} text="{bytes(gpu.memory_used_bytes)} of {bytes(gpu.memory_total_bytes)}" />
				{/if}
				{#if gpu.watts != null}
					<Meter label="Power" value={gpu.watts} max={gpu.watts_limit ?? gpu.watts} text="{gpu.watts.toFixed(0)} W{gpu.watts_limit ? ` of ${gpu.watts_limit.toFixed(0)} W` : ''}" />
				{/if}
				{#if gpu.celsius != null}<Meter label="Temperature" value={gpu.celsius} text={celsius(gpu.celsius)} />{/if}
			</div>
		</Card>
	{/each}
	{#if batteries.length}
		<Card title="Batteries" icon="battery">
			<div class="space-y-3">
				{#each batteries as b (b.name)}
					<!-- The meter warns when nearly full, which is wrong for a charge. -->
					<div class="flex justify-between gap-3 text-sm">
						<span>{b.model || b.name}</span>
						<span class="text-muted tabular-nums">{percent(b.percent)}, {b.charge.toLowerCase()}{b.health_percent ? `, health ${percent(b.health_percent)}` : ''}{b.cycles ? `, ${b.cycles} cycles` : ''}</span>
					</div>
				{/each}
			</div>
		</Card>
	{/if}
	{#if arrays.length || pools.length}
		<Card title="RAID and ZFS" icon="shield">
			<ul class="space-y-4">
				{#each arrays as a (a.name)}
					<li class="space-y-1 text-sm">
						<div class="flex flex-wrap gap-3"><strong>{a.name}</strong><Badge status={a.status} label={a.missing ? `${a.missing} of ${a.disks} disks missing` : a.state} /></div>
						<p class="text-muted">{a.level}, {a.disks} disks{a.activity ? `, ${a.activity}` : ''}</p>
					</li>
				{/each}
				{#each pools as p (p.name)}
					<li class="space-y-1 text-sm">
						<div class="flex flex-wrap gap-3"><strong>{p.name}</strong><Badge status={p.status} label={p.health.toLowerCase()} /></div>
						<Meter label="Capacity" value={p.used_bytes} max={p.size_bytes} text="{bytes(p.used_bytes)} of {bytes(p.size_bytes)}" />
						<p class="text-muted">{p.scan || 'Never scrubbed'}. {p.errors}.</p>
						{#each p.datasets.slice(1) as d (d.name)}
							<p class="flex justify-between gap-3"><span class="truncate">{d.name}</span><span class="text-muted tabular-nums">{bytes(d.used_bytes)}</span></p>
						{/each}
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

{#if disks.length}
	<Card title="Disk health" icon="disk">
		<Table label="Disks" columns={DISKS} rows={disks}>
			{#snippet row(d)}
				<td class="cell font-medium">{d.device}</td>
				<td class="cell">{d.model || '–'}</td>
				<td class="cell">{smart(d)}</td>
				<td class="cell tabular-nums">{celsius(d.celsius)}</td>
				<td class="cell tabular-nums">{percent(d.wear_percent)}</td>
				<td class="cell tabular-nums">{bad(d)}</td>
				<td class="cell tabular-nums">{d.power_on_hours ?? '–'}</td>
				<td class="cell"><Badge status={d.status} /></td>
			{/snippet}
		</Table>
	</Card>
{/if}

{#if sensors.length}
	<Card title="Sensors" icon="temperature">
		<Table label="Sensors" columns={SENSORS} rows={sensors}>
			{#snippet row(s)}
				<td class="cell">{s.name}</td>
				<td class="cell tabular-nums">{reading(s.value, s.kind)}</td>
				<td class="cell tabular-nums">{reading(s.limit, s.kind)}</td>
				<td class="cell"><Badge status={s.status} /></td>
			{/snippet}
		</Table>
	</Card>
{/if}

{#if inventory}
	<Card title="Inventory" icon="info">
		<dl class="grid gap-x-8 gap-y-2 text-sm md:grid-cols-2">
			{#each facts as [label, value] (label)}
				<div class="flex justify-between gap-4 border-b border-line py-1"><dt class="text-muted">{label}</dt><dd class="text-right break-words">{value}</dd></div>
			{/each}
		</dl>
		{#if inventory.devices.length}
			<details class="mt-3 text-sm">
				<summary class="cursor-pointer font-medium">{inventory.devices.length} PCI and USB devices</summary>
				<ul class="mt-2 space-y-1 text-muted">{#each inventory.devices as device}<li>{device}</li>{/each}</ul>
			</details>
		{/if}
		<p class="mt-3 text-xs text-muted">Read {when(state.inventory.updated)}</p>
	</Card>
{/if}
