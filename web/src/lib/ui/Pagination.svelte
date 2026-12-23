<script>
	import Icon from './Icon.svelte';
	import { pageList } from './dates.js';

	/** Bind `page` (from 1) and `size`; the caller slices its rows. */
	let { total, page = $bindable(1), size = $bindable(10), sizes = [5, 10, 25, 50], label = 'Pages' } = $props();

	let pages = $derived(Math.max(1, Math.ceil(total / size)));
	let current = $derived(Math.min(page, pages));
	// A filter can leave the page past the end.
	$effect(() => {
		if (page !== current) page = current;
	});

	const step = 'btn min-w-10 px-2';
</script>

<nav class="flex flex-wrap items-center gap-x-4 gap-y-2 text-sm" aria-label={label}>
	<p class="text-muted tabular-nums" role="status">
		{total ? `${(current - 1) * size + 1}–${Math.min(current * size, total)} of ${total}` : 'Nothing to show'}
	</p>
	<label class="flex items-center gap-2 text-muted">
		Rows
		<select class="field" bind:value={size} onchange={() => (page = 1)}>
			{#each sizes as n}<option value={n}>{n}</option>{/each}
		</select>
	</label>
	<ul class="ml-auto flex flex-wrap items-center gap-1">
		<li><button class={step} type="button" aria-label="First page" disabled={current === 1} onclick={() => (page = 1)}><Icon name="chevrons-left" size={16} /></button></li>
		<li><button class={step} type="button" aria-label="Previous page" disabled={current === 1} onclick={() => (page = current - 1)}><Icon name="chevron-left" size={16} /></button></li>
		{#each pageList(current, pages) as n}
			<li>
				{#if n === null}
					<span class="px-1 text-muted" aria-hidden="true">…</span>
				{:else}
					<button class={n === current ? 'btn-primary min-w-10 px-2' : step} type="button" aria-label="Page {n}" aria-current={n === current ? 'page' : undefined} onclick={() => (page = n)}>{n}</button>
				{/if}
			</li>
		{/each}
		<li><button class={step} type="button" aria-label="Next page" disabled={current === pages} onclick={() => (page = current + 1)}><Icon name="chevron-right" size={16} /></button></li>
		<li><button class={step} type="button" aria-label="Last page" disabled={current === pages} onclick={() => (page = pages)}><Icon name="chevrons-right" size={16} /></button></li>
	</ul>
</nav>
