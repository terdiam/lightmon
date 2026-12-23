<script>
	/** A tiny trend line; decorative, the number beside it carries the value. */
	let { values, class: className = '' } = $props();

	let points = $derived.by(() => {
		const low = Math.min(...values);
		const span = Math.max(...values) - low || 1;
		return values.map((v, i) => `${(i / Math.max(values.length - 1, 1)) * 100},${26 - ((v - low) / span) * 24}`).join(' ');
	});
</script>

<svg class="draw h-7 w-full {className}" viewBox="0 0 100 28" preserveAspectRatio="none" aria-hidden="true">
	<polygon points="0,28 {points} 100,28" fill="currentColor" opacity="0.15" />
	<polyline {points} fill="none" stroke="currentColor" stroke-width="1.5" vector-effect="non-scaling-stroke" />
</svg>
