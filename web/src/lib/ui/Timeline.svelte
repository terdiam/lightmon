<script>
	// Bars of a check's past, one per stretch of time. Point at one to read it below.
	import { STATUS } from './status.js';

	/** `label`: what it is about. `bars`: `{ time, status, words }`, oldest first. `now`: epoch seconds. */
	let { label, bars, now } = $props();

	let pointed = $state(null);
	let bad = $derived(bars.filter((b) => b.status === 'crit' || b.status === 'warn').length);
	let known = $derived(bars.filter((b) => b.status !== 'off').length);

	const clock = (t) => new Date(t * 1000).toLocaleString('en-US', { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
	const ago = (s) => (s < 7200 ? `${Math.round(s / 60)}m ago` : s < 172800 ? `${Math.round(s / 3600)}h ago` : `${Math.round(s / 86400)}d ago`);
	let from = $derived(ago(now - bars[0].time));
</script>

<div class="w-64">
	<div class="draw flex h-6 items-center" role="img" aria-label="{label}, {from} until now: {known ? `${bad} of ${known} stretches had a problem` : 'no data yet'}" onpointerleave={() => (pointed = null)}>
		{#each bars as bar (bar.time)}
			<!-- The gap belongs to the bar, so there is always one under the pointer. Problems are also taller. -->
			<span class="group flex h-full flex-1 items-center px-px" onpointerenter={() => (pointed = bar)}>
				<span class="w-full rounded-full {STATUS[bar.status].bar} {bar.status === 'ok' ? 'h-4' : bar.status === 'off' ? 'h-2' : 'h-6'} group-hover:brightness-125"></span>
			</span>
		{/each}
	</div>
	<div class="mt-1 flex h-4 items-center gap-2 text-xs text-muted" aria-hidden="true">
		{#if pointed}
			<span class="truncate"><span class="font-medium text-ink">{clock(pointed.time)}</span> {pointed.words}</span>
		{:else}
			<span>{from}</span><span class="h-px flex-1 bg-line"></span><span>now</span>
		{/if}
	</div>
</div>
