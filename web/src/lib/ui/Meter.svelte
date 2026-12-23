<script>
	/** `value` out of `max`; turns amber at 75% and red at 90%. `null` means unknown. */
	let { label, value, max = 100, text = '', compact = false, hint = '' } = $props();

	let ratio = $derived(max ? Math.min((value ?? 0) / max, 1) : 0);
</script>

{#snippet bar()}
	<div
		class="h-1.5 overflow-hidden rounded-full bg-line {compact ? 'flex-1' : 'mt-1'}"
		role="meter"
		aria-label={label}
		aria-valuemin="0"
		aria-valuemax="100"
		aria-valuenow={Math.round(ratio * 100)}
		aria-valuetext={value == null ? 'No data' : text || undefined}
	>
		<div
			class="grow h-full {ratio >= 0.9 ? 'bg-danger' : ratio >= 0.75 ? 'bg-warn' : 'bg-accent'}"
			style:width="{ratio * 100}%"
		></div>
	</div>
{/snippet}

{#if compact}
	<div class="min-w-0" title={hint ? `${label} ${hint}` : label}>
		<div class="text-xs text-muted @5xl:hidden">{label}</div>
		<div class="flex items-center gap-2">
			{@render bar()}
			<span class="w-9 text-right tabular-nums">{value == null ? '–' : `${Math.round(ratio * 100)}%`}</span>
		</div>
		{#if hint}<div class="truncate text-xs text-muted">{hint}</div>{/if}
	</div>
{:else}
	<div class="min-w-0 text-sm">
		<div class="flex justify-between gap-2">
			<span class="truncate">{label}</span>
			<span class="text-muted tabular-nums">{value == null ? '–' : text || `${Math.round(ratio * 100)}%`}</span>
		</div>
		{@render bar()}
	</div>
{/if}
