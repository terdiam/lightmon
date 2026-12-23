<script>
	// A host group's icon in its colour, with its name.
	import { look } from '../groups.js';
	import Icon from './Icon.svelte';

	/** `tile` puts the icon on a tinted square; without `label` the name has to stand next to it. */
	let { group, tile = false, label = true, class: className = '' } = $props();
	let { icon, color } = $derived(look(group));
</script>

<span class="inline-flex min-w-0 max-w-full items-center gap-1.5 {className}" style:--tint="var(--group-{color})">
	<span class="shrink-0 text-(--tint) {tile ? 'grid size-8 place-content-center rounded-md bg-(--tint)/15' : ''}"><Icon name={icon} size={tile ? 18 : 14} /></span>
	{#if label}<span class="truncate">{group.name}</span>{/if}
</span>
