<script>
	// Any number of choices from a long list: search, scroll, tick.
	import GroupTag from './GroupTag.svelte';
	import Icon from './Icon.svelte';

	/** `options`: `{ value, label, hint?, group? }`, `group` shows a host group's icon; `value` is the array of chosen values. */
	let { legend, options, value = $bindable([]), icon = undefined, hint = '', empty = 'None yet.' } = $props();

	let query = $state('');
	// What was chosen at first comes first; later ticks do not move rows under the pointer.
	// svelte-ignore state_referenced_locally
	const first = new Set(value);
	let sorted = $derived([...options].sort((a, b) => first.has(b.value) - first.has(a.value) || a.label.localeCompare(b.label, undefined, { numeric: true })));
	let shown = $derived(sorted.filter((o) => o.label.toLowerCase().includes(query.trim().toLowerCase())));

	const toggle = (option, on) => (value = on ? [...value, option] : value.filter((v) => v !== option));
	// Enter in the search box must not submit the form around it.
	const stay = (event) => event.key === 'Enter' && event.preventDefault();
</script>

<fieldset class="min-w-0 text-sm">
	<legend class="flex items-center gap-1.5 font-medium">
		{#if icon}<Icon name={icon} size={16} class="text-muted" />{/if}{legend}
		<span class="font-normal text-muted tabular-nums" role="status">{value.length} of {options.length} chosen</span>
	</legend>
	{#if hint}<p class="text-muted">{hint}</p>{/if}
	<div class="mt-2 overflow-hidden rounded-md border border-line">
		{#if options.length > 8}
			<input class="field w-full rounded-none border-0 border-b" type="search" aria-label="Search {legend.toLowerCase()}" placeholder="Search" autocomplete="off" bind:value={query} onkeydown={stay} />
		{/if}
		<div class="max-h-72 overflow-y-auto overscroll-contain">
			{#each shown as option (option.value)}
				<label class="flex min-h-9 cursor-pointer items-center gap-3 px-3 py-1 hover:bg-line pointer-coarse:min-h-11">
					<input type="checkbox" checked={value.includes(option.value)} onchange={(e) => toggle(option.value, e.currentTarget.checked)} />
					<span class="min-w-0 flex-1 wrap-anywhere">{#if option.group}<GroupTag group={option.group} />{:else}{option.label}{/if}</span>
					{#if option.hint}<span class="shrink-0 text-right text-muted">{option.hint}</span>{/if}
				</label>
			{:else}
				<p class="px-3 py-2 text-muted">{options.length ? 'Nothing matches.' : empty}</p>
			{/each}
		</div>
	</div>
</fieldset>
