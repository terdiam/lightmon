<script>
	// One choice as cards, each with an icon and a line of explanation.
	import Icon from './Icon.svelte';

	/** `options`: `{ value, label, hint?, icon? }`. */
	let { legend, options, value = $bindable() } = $props();

	const name = $props.id();
</script>

<fieldset class="text-sm">
	<legend class="mb-1 font-medium">{legend}</legend>
	<div class="grid grid-cols-[repeat(auto-fit,minmax(min(100%,13rem),1fr))] gap-2">
		{#each options as option (option.value)}
			<label class="flex cursor-pointer items-start gap-3 rounded-md border p-3 transition-colors {value === option.value ? 'border-accent bg-accent/10' : 'border-line hover:border-muted'}">
				<input type="radio" {name} value={option.value} bind:group={value} />
				<span class="min-w-0">
					<span class="flex items-center gap-1.5 font-medium">{#if option.icon}<Icon name={option.icon} size={16} />{/if}{option.label}</span>
					{#if option.hint}<span class="block text-muted">{option.hint}</span>{/if}
				</span>
			</label>
		{/each}
	</div>
</fieldset>
