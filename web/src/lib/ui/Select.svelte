<script>
	import Icon from './Icon.svelte';

	/** `options` are strings or `[value, label]`. */
	let { label, options, value = $bindable(), icon = undefined, hint = '', class: className = '', ...rest } = $props();

	const id = $props.id();
	let pairs = $derived(options.map((o) => (Array.isArray(o) ? o : [o, o])));
</script>

<div class="flex flex-col gap-1 text-sm {className}">
	<label for={id} class="flex items-center gap-1.5 font-medium">
		{#if icon}<Icon name={icon} size={16} class="text-muted" />{/if}{label}
	</label>
	<select {id} class="field" aria-describedby={hint ? `${id}-hint` : undefined} bind:value {...rest}>
		{#each pairs as [option, text] (option)}<option value={option}>{text}</option>{/each}
	</select>
	{#if hint}<p id="{id}-hint" class="text-muted">{hint}</p>{/if}
</div>
