<script>
	/** The user's photo, or their initial on a coloured disc. */
	let { name, src = null, size = 32 } = $props();
</script>

{#if src}
	<img class="shrink-0 rounded-full object-cover" {src} alt="" width={size} height={size} style:width="{size}px" style:height="{size}px" />
{:else}
	<span class="grid shrink-0 place-content-center rounded-full bg-accent font-semibold text-on-accent uppercase" style:width="{size}px" style:height="{size}px" style:font-size="{size * 0.42}px" aria-hidden="true">{name.slice(0, 1)}</span>
{/if}
