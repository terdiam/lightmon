<script>
	// The last hour at a glance: dials for what is used now, small trends, and who uses most.
	import { number, percent, rate } from '#lib/format.js';
	import { call } from '#lib/session.svelte.js';
	import Gauge from '#lib/ui/Gauge.svelte';
	import Meter from '#lib/ui/Meter.svelte';
	import Sparkline from '#lib/ui/Sparkline.svelte';

	/** `hostId`: one host, else all. `tops`: `[title, [{ key, label, value, max, text, href }]]`. */
	let { hostId = null, tops = [] } = $props();

	let past = $state(null);
	$effect(() => {
		const host_id = hostId;
		let gone = false;
		// The page itself reports a server that does not answer.
		const load = () => call('overview', { host_id }).then((found) => gone || (past = found), () => {});
		load();
		const timer = setInterval(load, 60_000);
		return () => ((gone = true), clearInterval(timer));
	});

	// Percentages and load of several hosts are averages.
	let named = $derived((label) => (hostId ? label : `Average ${label.replace(/^[A-Z](?=[a-z])/, (c) => c.toLowerCase())}`));
	const DIALS = [
		['disk_io_read_bytes_per_second', 'Disk reads', 'var(--series-1)'],
		['disk_io_write_bytes_per_second', 'Disk writes', 'var(--series-2)'],
		['cpu_percent', 'CPU'],
		['memory_percent', 'Memory'],
		['net_rx_bytes_per_second', 'Network in', 'var(--series-1)'],
		['net_tx_bytes_per_second', 'Network out', 'var(--series-2)']
	];
	const TRENDS = [
		['pressure_cpu_percent', 'CPU pressure', percent],
		['pressure_memory_percent', 'Memory pressure', percent],
		['pressure_io_percent', 'Disk pressure', percent],
		['load_1', 'Load (1 min)', number]
	];
	const read = (list) => list.filter(([name]) => past?.[name]?.length).map(([name, ...rest]) => {
		const values = past[name].map((p) => p[1]);
		return { values, now: values.at(-1), peak: Math.max(...values), rest };
	});
	let dials = $derived(read(DIALS));
	let trends = $derived(read(TRENDS));
</script>

{#if dials.length}
	<section class="enter flex flex-wrap gap-4" aria-label="Last hour">
		{#each dials as { now, peak, rest: [label, color] } (label)}
			{const [text, unit] = $derived(rate(now).split(' '))}
			<div class="card flex min-w-36 flex-1 flex-col {color ? '' : 'xl:flex-[1.4]'}">
				{#if color}
					<Gauge ring {label} value={now} max={peak} {text} {unit} {color} detail="1h peak {rate(peak)}" />
				{:else}
					<Gauge label={named(label)} value={now} text={now.toFixed(1)} unit="%" detail="1h peak {percent(peak)}" />
				{/if}
			</div>
		{/each}
		{#each trends as { values, now, peak, rest: [label, format] } (label)}
			<div class="card flex min-w-36 flex-1 flex-col">
				<h3 class="text-sm font-medium">{named(label)}</h3>
				<p class="mt-2 text-3xl leading-none font-semibold tabular-nums">{format(now)}</p>
				<p class="mt-1 text-xs text-muted">1h peak {format(peak)}</p>
				<Sparkline {values} class="mt-auto h-16! text-accent" />
			</div>
		{/each}
		<!-- Side by side on a line of their own, however many trends there are. -->
		<div class="flex basis-full flex-wrap gap-4 empty:hidden">
			{#each tops.filter(([, items]) => items.length) as [title, items] (title)}
				<div class="card min-w-64 flex-1">
					<h3 class="mb-3 text-sm font-medium">{title}</h3>
					<ol class="space-y-2.5">
						{#each items as { key, label, value, max, text, href } (key)}
							<li>
								{#if href}<a class="block hover:underline" {href}><Meter {label} {value} {max} {text} /></a>{:else}<Meter {label} {value} {max} {text} />{/if}
							</li>
						{/each}
					</ol>
				</div>
			{/each}
		</div>
	</section>
{/if}
