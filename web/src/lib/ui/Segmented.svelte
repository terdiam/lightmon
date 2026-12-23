<script>
	/** One choice out of a few. `options` are strings or `[value, label]`. */
	let { label, options, value = $bindable() } = $props();

	let pairs = $derived(options.map((o) => (Array.isArray(o) ? o : [o, o])));
</script>

<div class="inline-flex max-w-full flex-wrap gap-0.5 rounded-lg border border-line bg-surface p-0.5" role="group" aria-label={label}>
	{#each pairs as [option, text] (option)}
		<button
			class="min-h-8 cursor-pointer rounded-md px-3 text-sm font-medium transition-colors pointer-coarse:min-h-11 {value === option ? 'bg-accent text-on-accent' : 'text-muted hover:bg-line hover:text-ink'}"
			type="button"
			aria-pressed={value === option}
			onclick={() => (value = option)}>{text}</button
		>
	{/each}
</div>
