<script>
	/**
	 * A dial for one value out of `max`. As a gauge it is open below and turns amber at
	 * 75% and red at 90%, like Meter; as a `ring` it is closed and keeps its `color`.
	 */
	let { label, value, max = 100, text, unit = '', detail = '', ring = false, color = 'var(--accent)' } = $props();

	let ratio = $derived(max && value ? Math.min(value / max, 1) : 0);
	let sweep = $derived(ring ? 100 : 75);
	let paint = $derived(ring ? color : ratio >= 0.9 ? 'var(--danger)' : ratio >= 0.75 ? 'var(--warn)' : color);
</script>

<div class="flex flex-col items-center text-center">
	<h3 class="text-sm font-medium">{label}</h3>
	<div
		class="relative mt-2 w-full {ring ? 'max-w-28' : 'max-w-36'}"
		role="meter"
		aria-label={label}
		aria-valuemin="0"
		aria-valuemax="100"
		aria-valuenow={Math.round(ratio * 100)}
		aria-valuetext="{text} {unit}{detail ? `, ${detail}` : ''}"
	>
		<svg class="block w-full" viewBox="0 0 100 100" fill="none" stroke-width={ring ? 6 : 11} aria-hidden="true">
			<g transform="rotate({ring ? -90 : 135} 50 50)">
				<circle cx="50" cy="50" r="44" pathLength="100" stroke="var(--line)" stroke-dasharray="{sweep} 100" />
				<circle class="dial" cx="50" cy="50" r="44" pathLength="100" stroke={paint} stroke-dasharray="{ratio * sweep} 100" opacity={ratio ? 1 : 0} />
			</g>
		</svg>
		<!-- Repeats the meter's own text. -->
		<div class="absolute inset-0 flex flex-col items-center justify-center" aria-hidden="true">
			<span class="font-semibold tabular-nums {ring ? 'text-xl' : 'text-3xl'} leading-none">{text}</span>
			<span class="mt-1 text-xs text-muted">{unit}</span>
		</div>
		{#if !ring}
			<div class="absolute inset-x-4 bottom-0 flex justify-between text-xs text-muted tabular-nums" aria-hidden="true"><span>0</span><span>{max}</span></div>
		{/if}
	</div>
	{#if detail}<p class="mt-2 text-xs text-muted" aria-hidden="true">{detail}</p>{/if}
</div>
