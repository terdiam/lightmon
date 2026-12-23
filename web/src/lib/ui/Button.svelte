<script>
	import Icon from './Icon.svelte';

	/** `variant`: secondary, primary or danger. `busy` disables and shows a spinner. */
	let { variant = 'secondary', icon = undefined, busy = false, type = 'button', class: className = '', children = undefined, ...rest } = $props();

	const VARIANTS = { secondary: 'btn', primary: 'btn-primary', danger: 'btn text-danger' };
</script>

<button {type} class="{VARIANTS[variant]} {className}" aria-busy={busy || undefined} {...rest} disabled={busy || rest.disabled}>
	{#if busy}
		<span class="size-4 animate-spin rounded-full border-2 border-current border-r-transparent" aria-hidden="true"></span>
	{:else if icon}
		<Icon name={icon} size={16} />
	{/if}
	{@render children?.()}
</button>
