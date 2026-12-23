<script>
	// One full-width settings row: what it is on the left, its controls on the right.
	// Put rows in `<div class="@container divide-y divide-line border-y border-line">`.
	import Icon from './Icon.svelte';

	/** `status` and `problem` show the outcome next to the controls that caused it. */
	let { title, icon, hint = '', status = '', problem = '', badge = undefined, children } = $props();

	const id = $props.id();
</script>

<section class="grid gap-x-10 gap-y-4 py-6 @3xl:grid-cols-[16rem_minmax(0,1fr)] @6xl:grid-cols-[22rem_minmax(0,1fr)]" aria-labelledby={id}>
	<div class="space-y-1">
		<div class="flex flex-wrap items-center gap-2">
			<Icon name={icon} class="text-muted" />
			<h2 {id} class="font-semibold">{title}</h2>
			{@render badge?.()}
		</div>
		{#if hint}<p class="max-w-prose text-sm text-muted">{hint}</p>{/if}
	</div>
	<div class="min-w-0">
		{@render children()}
		<p class="text-sm text-good not-empty:mt-3" role="status">{status}</p>
		<p class="text-sm text-danger not-empty:mt-3" role="alert">{problem}</p>
	</div>
</section>
