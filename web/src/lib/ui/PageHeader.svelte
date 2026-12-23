<script>
	/** `children`: controls on the right. `lead`: a mark before the title. `status` and `problem`: the outcome of the last action. */
	let { title, subtitle = undefined, status = '', problem = '', children = undefined, lead = undefined } = $props();
</script>

<header>
	<div class="flex flex-wrap items-center gap-3">
		{@render lead?.()}
		<div class="min-w-0">
			<h1 class="text-2xl font-semibold tracking-tight wrap-anywhere">{title}</h1>
			{#if subtitle}<p class="text-sm text-muted">{subtitle}</p>{/if}
		</div>
		{#if children}<div class="ml-auto flex flex-wrap items-center gap-2">{@render children()}</div>{/if}
	</div>
	<p class="text-sm text-good not-empty:mt-2" role="status">{status}</p>
	<p class="text-sm text-danger not-empty:mt-2" role="alert">{problem}</p>
</header>
