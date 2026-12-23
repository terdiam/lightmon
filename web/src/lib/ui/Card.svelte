<script>
	import Icon from './Icon.svelte';

	let { title = undefined, icon = undefined, actions = undefined, children, class: className = '' } = $props();
</script>

<section class="card min-w-0 {className}">
	{#if title}
		<div class="mb-3 flex flex-wrap items-center gap-2">
			{#if icon}<Icon name={icon} class="text-muted" />{/if}
			<h2 class="font-semibold">{title}</h2>
			<div class="ml-auto flex flex-wrap gap-2">{@render actions?.()}</div>
		</div>
	{/if}
	{@render children()}
</section>
