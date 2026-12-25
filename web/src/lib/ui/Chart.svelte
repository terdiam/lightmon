<script>
	import { align } from './align.js';
	import uPlot from 'uplot';
	import { when } from '../format.js';
	import { theme } from './theme.svelte.js';

	/**
	 * `lines`: `{ label, points: [[epochSeconds, value]] }`. With `stacked` they pile up
	 * to a total; otherwise each is its own area. `colors` overrides the palette.
	 * `expected`: `[[epochSeconds, low, high]]`, a shaded normal range behind one line.
	 */
	let { title, subtitle = '', lines, step, format, max = null, stacked = false, colors = null, expected = null } = $props();

	let box = $state();
	let width = $state(0);
	let scheme = $state(0);
	let filter = $state('');
	let tip = $state(null);

	// Up to three series use the validated tokens; many get evenly spaced hues, and
	// are told apart by name in the tooltip, filter and table.
	let palette = $derived(
		lines.map((_, i) => colors?.[i] ?? (lines.length <= 3 ? `var(--series-${i + 1})` : `hsl(${Math.round((i * 360) / lines.length)} 55% 55%)`))
	);
	// A colour stays with its series when the filter hides others.
	let shown = $derived(
		lines.map((line, i) => ({ ...line, color: palette[i] })).filter((l) => l.label.toLowerCase().includes(filter.toLowerCase()))
	);

	let data = $derived(align(shown.map((line) => line.points), step));

	$effect(() => {
		const query = matchMedia('(prefers-color-scheme: dark)');
		const repaint = () => scheme++;
		query.addEventListener('change', repaint);
		return () => query.removeEventListener('change', repaint);
	});

	// The headline: one series, or the total of a stack.
	let summary = $derived.by(() => {
		if (!stacked && shown.length !== 1) return null;
		const [x, ...raw] = data;
		const totals = x.map((_, t) => (raw.every((v) => v[t] == null) ? null : raw.reduce((sum, v) => sum + (v[t] ?? 0), 0))).filter((v) => v != null);
		if (!totals.length) return null;
		return { now: totals.at(-1), average: totals.reduce((a, b) => a + b, 0) / totals.length, peak: Math.max(...totals) };
	});
	const latest = (label) => shown.find((l) => l.label === label)?.points.at(-1)?.[1];

	// What gets drawn: running totals when stacked, the values themselves otherwise.
	let drawn = $derived.by(() => {
		const [x, ...raw] = data;
		if (!stacked) return data;
		const total = new Array(x.length).fill(0);
		return [x, ...raw.map((values) => values.map((v, t) => (v == null ? null : (total[t] += v))))];
	});

	// The normal range on the chart's time axis.
	let range = $derived.by(() => {
		if (!expected) return [];
		const at = new Map(expected.map(([t, low, high]) => [t, [low, high]]));
		return [0, 1].map((side) => data[0].map((t) => at.get(t)?.[side] ?? null));
	});

	$effect(() => {
		scheme;
		theme.choice;
		if (!box || !width) return;
		// A canvas cannot use light-dark(); let the browser resolve each colour.
		const probe = box.appendChild(document.createElement('i'));
		const resolve = (value) => {
			probe.style.color = value;
			return getComputedStyle(probe).color;
		};
		const tint = (value, amount) => resolve(`color-mix(in srgb, ${value} ${amount}%, transparent)`);
		const axis = { stroke: resolve('var(--muted)'), grid: { stroke: resolve('var(--line)'), width: 1 }, ticks: { show: false } };
		const plotted = shown;
		// "4:55 PM" within a day, the date beyond that.
		const long = data[0].at(-1) - data[0][0] > 90_000;
		const clock = (t) =>
			new Date(t * 1000).toLocaleString('en-US', long ? { month: 'short', day: 'numeric' } : { hour: 'numeric', minute: '2-digit' });
		const tick = (v) => format(v).replace(/\.0+(?=\D|$)/, '');
		const values = data;
		const options = {
			width,
			height: 190,
			legend: { show: false },
			// One moment on every chart of the page, to see what else moved with it.
			cursor: { y: false, points: { size: 8 }, sync: { key: 'time', scales: ['x', null] } },
			scales: { y: { range: (_u, _min, top) => [0, max ?? Math.max(top * 1.1, 1)] } },
			axes: [
				{ ...axis, grid: { show: false }, space: 72, values: (_u, ticks) => ticks.map(clock) },
				{ ...axis, size: 68, values: (_u, ticks) => ticks.map(tick).map((text, i, all) => (text === all[i - 1] ? '' : text)) }
			],
			series: [
				{},
				...plotted.map((line, i) => ({
					label: line.label,
					stroke: resolve(line.color),
					// Stacked layers above the first are filled by their band instead.
					fill: expected ? undefined : !stacked || i === 0 ? tint(line.color, 40) : undefined,
					width: 1.5,
					paths: uPlot.paths.spline(),
					points: { show: false }
				})),
				// Upper then lower edge of the normal range.
				...(expected ? ['Normal high', 'Normal low'].map((label) => ({ label, stroke: tint('var(--muted)', 60), width: 1, dash: [4, 4], paths: uPlot.paths.spline(), points: { show: false } })) : [])
			],
			bands: expected
				? [{ series: [plotted.length + 1, plotted.length + 2], fill: tint('var(--muted)', 18) }]
				: stacked
					? plotted.slice(1).map((line, i) => ({ series: [i + 2, i + 1], fill: tint(line.color, 40) }))
					: [],
			hooks: {
				setCursor: [
					(u) => {
						const i = u.cursor.idx;
						if (i == null || u.cursor.left < 0) return (tip = null);
						const normal = range.length && range[0][i] != null ? `${format(range[0][i])} – ${format(range[1][i])}` : '';
						tip = {
							normal,
							x: u.over.offsetLeft + u.cursor.left,
							time: when(values[0][i]),
							rows: plotted
								.map((line, n) => ({ label: line.label, color: line.color, value: values[n + 1][i] }))
								.sort((a, b) => (b.value ?? 0) - (a.value ?? 0))
						};
					}
				]
			}
		};
		probe.remove();
		const plot = new uPlot(options, expected ? [...drawn, range[1], range[0]] : drawn, box);
		return () => {
			tip = null;
			plot.destroy();
		};
	});
</script>

<figure class="card flex min-w-0 flex-col">
	<figcaption class="mb-3 flex items-start justify-between gap-3">
		<span class="min-w-0">
			<span class="block text-lg font-semibold">{title}</span>
			{#if subtitle}<span class="block text-sm text-muted">{subtitle}</span>{/if}
		</span>
		{#if lines.length > 3}
			<input class="field w-28 shrink-0 text-sm sm:w-40" type="search" placeholder="Filter…" aria-label="Filter {title}" bind:value={filter} />
		{/if}
	</figcaption>
	{#if summary}
		<dl class="mb-2 flex flex-wrap items-baseline gap-x-5 gap-y-1">
			<div>
				<dt class="sr-only">Now</dt>
				<dd class="text-2xl leading-none font-semibold tabular-nums">{format(summary.now)}</dd>
			</div>
			<div class="flex gap-1.5 text-xs text-muted"><dt>Average</dt><dd class="font-medium text-ink tabular-nums">{format(summary.average)}</dd></div>
			<div class="flex gap-1.5 text-xs text-muted"><dt>Peak</dt><dd class="font-medium text-ink tabular-nums">{format(summary.peak)}</dd></div>
		</dl>
	{/if}
	<div class="relative">
		<div class="draw" bind:this={box} bind:clientWidth={width}></div>
		{#if tip}
			<div
				class="pointer-events-none absolute top-0 z-10 w-max rounded-lg border border-line bg-surface/95 p-3 text-xs shadow-xl"
				style:left={tip.x > width / 2 ? null : `${tip.x + 12}px`}
				style:right={tip.x > width / 2 ? `${width - tip.x + 12}px` : null}
			>
				<p class="mb-1 font-semibold">{tip.time}</p>
				<ul>
					{#each tip.rows as row (row.label)}
						<li class="flex items-center gap-2 leading-5">
							<span class="h-3 w-1 rounded-full" style:background={row.color}></span>
							<span class="text-muted">{row.label}</span>
							<span class="ml-auto pl-4 font-medium tabular-nums">{format(row.value)}</span>
						</li>
					{/each}
				</ul>
				{#if tip.normal}<p class="mt-1 text-muted">Normal: <span class="font-medium text-ink">{tip.normal}</span></p>{/if}
			</div>
		{/if}
	</div>
	{#if expected}
		<p class="mt-1 flex items-center gap-1.5 text-xs text-muted"><span class="h-2 w-3 rounded-sm bg-muted/40"></span>Shaded area: normal range for this time</p>
	{/if}
	{#if lines.length > 1 && lines.length <= 3}
		<ul class="mt-1 flex flex-wrap gap-4 text-xs text-muted">
			{#each shown as line (line.label)}
				<li class="flex items-center gap-1.5"><span class="h-2 w-3 rounded-sm" style:background={line.color}></span>{line.label} <span class="font-medium text-ink tabular-nums">{format(latest(line.label))}</span></li>
			{/each}
		</ul>
	{:else if filter && !shown.length}
		<p class="text-center text-sm text-muted">No series matches the filter.</p>
	{/if}
	<details class="mt-auto pt-2 text-sm text-muted">
		<summary class="cursor-pointer">Last 20 values as a table</summary>
		<!-- Focusable so the keyboard can scroll it. -->
		<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
		<div class="max-h-60 overflow-auto" role="region" aria-label="{title} values" tabindex="0">
			<table class="w-full">
				<thead>
					<tr>
						<th class="cell">Time</th>
						{#each shown as line}<th class="cell">{line.label}</th>{/each}
					</tr>
				</thead>
				<tbody>
					{#each data[0].slice(-20).reverse() as t, row}
						<tr>
							<td class="cell">{when(t)}</td>
							{#each shown as _, i}
								<td class="cell tabular-nums">{format(data[i + 1].at(-1 - row))}</td>
							{/each}
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	</details>
</figure>
