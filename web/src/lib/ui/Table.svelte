<script>
	/**
	 * A data table with search, column filters, sorting, pages and a column chooser.
	 * `columns`: see table.js; `row` renders the cells of one row. With more than three
	 * columns the reader picks which to show, remembered per table `label`.
	 * A column without `value` holds buttons. `actions`: what to do with the whole list, such as adding.
	 */
	import Checkbox from './Checkbox.svelte';
	import Icon from './Icon.svelte';
	import Pagination from './Pagination.svelte';
	import { arrange, choices } from './table.js';

	let { label, columns, rows, row, actions = undefined, sort: initial = undefined, sizes = [10, 25, 50], empty = 'Nothing matches. Reset the search and filters.' } = $props();

	// The columns with data.
	let fields = $derived(columns.filter((c) => c.value));
	let query = $state('');
	let filters = $state({});
	// svelte-ignore state_referenced_locally
	let sort = $state(initial);
	let page = $state(1);
	// svelte-ignore state_referenced_locally
	let size = $state(sizes[0]);

	let found = $derived(arrange(rows, fields, { query, filters, sort }));
	// Fewer rows can leave the chosen page past the end.
	let current = $derived(Math.min(page, Math.max(1, Math.ceil(found.length / size))));
	let visible = $derived(found.slice((current - 1) * size, current * size));
	let filtered = $derived(query !== '' || Object.values(filters).some(Boolean));

	function toggle(key) {
		sort = { key, down: sort?.key === key ? !sort.down : false };
		page = 1;
	}
	function reset() {
		query = '';
		filters = {};
		page = 1;
	}

	const id = $props.id();
	// Read once: a table keeps the same label for its whole life.
	// svelte-ignore state_referenced_locally
	const stored = `lightmon-columns:${label}`;
	let hidden = $state(load());
	let shown = $derived(fields.filter((c) => !hidden.includes(c.label)).length);
	// 1-based positions, matched by the nth-child rules in app.css.
	let hide = $derived(columns.flatMap((c, i) => (hidden.includes(c.label) ? [i + 1] : [])).join(' '));

	function load() {
		try {
			const saved = JSON.parse(localStorage.getItem(stored));
			// Ignore a saved choice that would hide every column.
			return Array.isArray(saved) && columns.some((c) => !saved.includes(c.label)) ? saved : [];
		} catch {
			return [];
		}
	}
	function save(next) {
		hidden = next;
		try {
			localStorage.setItem(stored, JSON.stringify(next));
		} catch {
			// Storage blocked: the choice lasts until reload.
		}
	}
</script>

<div class="mb-3 flex flex-wrap items-center gap-2">
	<input class="field min-w-40 flex-1 sm:max-w-56" type="search" aria-label="Search {label}" placeholder="Search" bind:value={query} oninput={() => (page = 1)} />
	{#each columns.filter((c) => c.filter) as column (column.label)}
		<select class="field w-auto" aria-label="Filter by {column.label}" value={filters[column.label] ?? ''} onchange={(e) => ((filters[column.label] = e.currentTarget.value), (page = 1))}>
			<option value="">{column.label}: all</option>
			{#each choices(rows, column) as choice (choice)}<option value={choice}>{column.label}: {choice}</option>{/each}
		</select>
	{/each}
	{#if filtered}<button class="btn" type="button" onclick={reset}>Reset</button>{/if}
	<span class="ml-auto text-sm text-muted tabular-nums" role="status">{found.length} of {rows.length}</span>
	{#if fields.length > 3}
		<button class="btn inline-flex items-center gap-2" type="button" popovertarget="{id}-columns" style:anchor-name="--{id}">
			<Icon name="eye" size={16} />Columns
			<span class="text-muted tabular-nums">{shown}/{fields.length}</span>
		</button>
		<div id="{id}-columns" popover class="pop columns-menu card w-56 text-ink shadow-xl" style:position-anchor="--{id}">
			<fieldset>
				<legend class="pb-1 text-xs font-semibold text-muted">Show in table</legend>
				{#each fields as column (column.label)}
					<!-- The last visible column cannot be switched off. -->
					<Checkbox
						label={column.label}
						checked={!hidden.includes(column.label)}
						disabled={shown === 1 && !hidden.includes(column.label)}
						onchange={(e) => save(e.currentTarget.checked ? hidden.filter((h) => h !== column.label) : [...hidden, column.label])}
					/>
				{/each}
			</fieldset>
			<button class="btn mt-2 w-full" type="button" disabled={!hidden.length} onclick={() => save([])}>Show all</button>
		</div>
	{/if}
	{@render actions?.()}
</div>

<!-- Focusable so the keyboard can scroll it. `relative` keeps the sr-only titles inside: without it they widen the page. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div class="relative overflow-x-auto rounded-lg border border-line" role="region" aria-label={label} tabindex="0">
	<table class="data-table w-full text-sm whitespace-nowrap {columns.at(-1).value ? '' : 'with-actions'}" data-hide={hide}>
		<thead>
			<tr>
				{#each columns as column (column.label)}
					{#if !column.value}<th class="cell" scope="col"><span class="sr-only">{column.label}</span></th>{:else}
					<th class="cell" scope="col" aria-sort={sort?.key === column.label ? (sort.down ? 'descending' : 'ascending') : undefined}>
						<button class="inline-flex cursor-pointer items-center gap-1 text-xs font-semibold text-muted hover:text-ink pointer-coarse:min-h-11" type="button" onclick={() => toggle(column.label)}>
							{column.label}
							<Icon name="chevron-down" size={14} class="{sort?.key === column.label ? 'text-accent' : 'opacity-40'} {sort?.key === column.label && !sort.down ? 'rotate-180' : ''}" />
						</button>
					</th>
					{/if}
				{/each}
			</tr>
		</thead>
		<tbody>
			{#each visible as item (item.id ?? item)}
				<tr class="enter">{@render row(item)}</tr>
			{:else}
				<tr><td class="cell text-muted" colspan={columns.length}>{empty}</td></tr>
			{/each}
		</tbody>
	</table>
</div>
{#if rows.length > sizes[0]}
	<div class="mt-3"><Pagination total={found.length} bind:page={() => current, (p) => (page = p)} bind:size {sizes} label="{label} pages" /></div>
{/if}

<style>
	@supports (position-area: bottom) {
		.columns-menu {
			inset: auto;
			margin: 4px 0;
			position-area: bottom span-left;
			position-try-fallbacks: flip-block;
		}
	}
</style>
