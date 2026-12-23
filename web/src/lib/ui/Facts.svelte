<script>
	// A strip of labelled facts about one thing.
	import Icon from './Icon.svelte';

	/** `items`: `[icon, label, value]`. */
	let { items } = $props();
</script>

<dl class="card grid grid-cols-2 gap-x-4 gap-y-3 sm:grid-cols-3 xl:grid-cols-6">
	{#each items as [icon, label, value] (label)}
		<div class="flex min-w-0 items-center gap-2.5">
			<Icon name={icon} size={20} class="text-muted" />
			<div class="min-w-0">
				<dt class="text-xs text-muted">{label}</dt>
				<dd class="truncate text-sm font-semibold tabular-nums" title={value}>{value}</dd>
			</div>
		</div>
	{/each}
</dl>
