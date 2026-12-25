<script>
	import { bytes, number, percent, rate } from '#lib/format.js';
	import Card from '#lib/ui/Card.svelte';
	import Chart from '#lib/ui/Chart.svelte';
	import { milliseconds } from '#lib/checks.js';
	import Meter from '#lib/ui/Meter.svelte';

	let { metrics } = $props();

	const series = (metric) => metrics.series.filter((s) => s.name === metric);
	const line = (metric, label, match = () => true) => ({ label, points: series(metric).find((s) => match(s.labels))?.points ?? [] });
	const values = (metric, key) => series(metric).map((s) => s.labels[key]);

	let mounts = $derived(
		values('disk_used_bytes', 'mount').map((mount) => {
			const at = (metric) => line(metric, '', (l) => l.mount === mount).points.at(-1)?.[1];
			return { mount, used: at('disk_used_bytes'), total: at('disk_total_bytes'), inodes: at('disk_inodes_percent') };
		})
	);
	let interfaces = $derived(values('net_rx_bytes_per_second', 'iface').filter((i) => i !== 'lo'));
	/** Only disks that did something in this range. */
	const busy = (device) => ['read', 'write'].some((way) => line(`disk_io_${way}_bytes_per_second`, '', (l) => l.device === device).points.some((p) => p[1] > 0));
	let devices = $derived(values('disk_io_read_bytes_per_second', 'device').filter(busy));
</script>

<div class="grid gap-4 lg:grid-cols-2">
	<Chart title="CPU usage" subtitle="Average across all cores" step={metrics.step} format={percent} max={100} lines={[line('cpu_percent', 'Used')]} />
	<Chart
		title="Load average"
		subtitle="Processes waiting to run"
		step={metrics.step}
		format={number}
		lines={[line('load_1', '1 min'), line('load_5', '5 min'), line('load_15', '15 min')]}
	/>
	<Chart
		title="Memory usage"
		subtitle="Memory and swap in use"
		step={metrics.step}
		format={bytes}
		lines={[
			line('memory_used_bytes', 'Memory used'),
			line('swap_used_bytes', 'Swap used'),
			...(series('zfs_arc_bytes').length ? [line('zfs_arc_bytes', 'ZFS cache')] : [])
		]}
	/>
	{#if series('pressure_cpu_percent').length}
		<Chart
			title="Pressure"
			subtitle="Share of time some task had to wait"
			step={metrics.step}
			format={percent}
			lines={[line('pressure_cpu_percent', 'CPU'), line('pressure_memory_percent', 'Memory'), line('pressure_io_percent', 'Disk')]}
		/>
	{/if}
	<Card title="Disk usage" icon="disk">
		<div class="space-y-3">
			{#each mounts as { mount, used, total, inodes } (mount)}
				<Meter label={mount} value={used} max={total} text="{bytes(used)} of {bytes(total)}{inodes > 75 ? `, ${percent(inodes)} of inodes` : ''}" />
			{/each}
		</div>
	</Card>
	<Chart
		title="Disk usage over time"
		subtitle="Space used on each filesystem"
		step={metrics.step}
		format={bytes}
		lines={mounts.map(({ mount }) => line('disk_used_bytes', mount, (l) => l.mount === mount))}
	/>
	{#each interfaces as iface (iface)}
		<Chart
			title="Network {iface}"
			subtitle="Traffic per second"
			step={metrics.step}
			format={rate}
			lines={[
				line('net_rx_bytes_per_second', 'Received', (l) => l.iface === iface),
				line('net_tx_bytes_per_second', 'Sent', (l) => l.iface === iface)
			]}
		/>
	{/each}
	{#each devices as device (device)}
		<Chart
			title="Disk I/O {device}"
			subtitle="Read and written per second"
			step={metrics.step}
			format={rate}
			lines={[
				line('disk_io_read_bytes_per_second', 'Read', (l) => l.device === device),
				line('disk_io_write_bytes_per_second', 'Write', (l) => l.device === device)
			]}
		/>
	{/each}
	{#if series('server_latency_ms').length}
		<Chart title="Latency to lightmon" subtitle="Time to connect from this host to the lightmon server" step={metrics.step} format={milliseconds} lines={[line('server_latency_ms', 'Latency')]} />
	{/if}
	{#if devices.length}
		<Chart
			title="Disk latency"
			subtitle="Average time per request"
			step={metrics.step}
			format={(v) => (v == null ? '–' : `${v.toFixed(1)} ms`)}
			lines={devices.slice(0, 8).map((device) => line('disk_io_latency_ms', device, (l) => l.device === device))}
		/>
	{/if}
</div>
