<script>
	// Date or date-range picker: a button that opens a keyboard-driven month grid.
	import { tick } from 'svelte';
	import Icon from './Icon.svelte';
	import { addDays, addMonths, fromISO, monthGrid, toISO } from './dates.js';

	/** Single: bind `value`. With `range`: bind `from` and `to`. Empty string means unset. */
	let { label, range = false, value = $bindable(''), from = $bindable(''), to = $bindable(''), min = '', max = '' } = $props();

	const id = $props.id();
	const today = toISO(new Date());
	const WEEKDAYS = ['Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa', 'Su'];
	const PRESETS = [['Today', 0], ['Last 7 days', 6], ['Last 30 days', 29]];
	const short = (iso) => fromISO(iso).toLocaleDateString(undefined, { dateStyle: 'medium' });

	let popover = $state();
	let grid = $state();
	let cursor = $state(today);
	let start = $state(''); // first click of a range

	let weeks = $derived(monthGrid(cursor));
	let text = $derived(
		range ? (from ? `${short(from)} – ${short(to)}` : 'Any date') : value ? short(value) : 'Pick a date'
	);

	const allowed = (iso) => (!min || iso >= min) && (!max || iso <= max);
	const selected = (iso) => (range ? iso === start || (!start && from && iso >= from && iso <= to) : iso === value);

	const focusCursor = () => tick().then(() => grid.querySelector(`[data-date="${cursor}"]`)?.focus());

	function opened(event) {
		if (event.newState !== 'open') return;
		start = '';
		cursor = (range ? to : value) || today;
		focusCursor();
	}

	function pick(iso) {
		cursor = iso;
		if (!range) value = iso;
		else if (!start) return void (start = iso);
		else [from, to] = [start, iso].sort();
		popover.hidePopover();
	}

	function preset(days) {
		[from, to] = [addDays(today, -days), today];
		popover.hidePopover();
	}

	function clear() {
		value = from = to = '';
		popover.hidePopover();
	}

	function keys(event) {
		const move = {
			ArrowLeft: () => addDays(cursor, -1),
			ArrowRight: () => addDays(cursor, 1),
			ArrowUp: () => addDays(cursor, -7),
			ArrowDown: () => addDays(cursor, 7),
			PageUp: () => addMonths(cursor, -1),
			PageDown: () => addMonths(cursor, 1)
		}[event.key];
		if (!move) return;
		event.preventDefault();
		cursor = move();
		focusCursor();
	}
</script>

<div class="flex flex-col gap-1 text-sm">
	<span id="{id}-label" class="font-medium">{label}</span>
	<button class="btn justify-start" type="button" popovertarget="{id}-calendar" aria-labelledby="{id}-label {id}-text" style:anchor-name="--{id}">
		<Icon name="calendar" size={16} class="text-muted" />
		<span id="{id}-text" class="whitespace-nowrap">{text}</span>
	</button>
	<div bind:this={popover} id="{id}-calendar" popover class="pop calendar card text-ink shadow-xl" style:position-anchor="--{id}" role="dialog" aria-label={label} ontoggle={opened}>
		<div class="flex items-center justify-between gap-2">
			<button class="btn px-2" type="button" aria-label="Previous month" onclick={() => (cursor = addMonths(cursor, -1))}><Icon name="chevron-left" size={16} /></button>
			<strong aria-live="polite">{fromISO(cursor).toLocaleDateString(undefined, { month: 'long', year: 'numeric' })}</strong>
			<button class="btn px-2" type="button" aria-label="Next month" onclick={() => (cursor = addMonths(cursor, 1))}><Icon name="chevron-right" size={16} /></button>
		</div>
		<!-- svelte-ignore a11y_interactive_supports_focus -->
		<table bind:this={grid} class="mt-2 border-collapse tabular-nums" role="grid" onkeydown={keys}>
			<thead>
				<tr>{#each WEEKDAYS as day}<th class="size-9 font-medium text-muted">{day}</th>{/each}</tr>
			</thead>
			<tbody>
				{#each weeks as week}
					<tr>
						{#each week as iso}
							<td class="p-0" aria-selected={iso ? selected(iso) : undefined}>
								{#if iso}
									<button
										class="size-9 cursor-pointer rounded-md disabled:cursor-not-allowed disabled:opacity-35 {selected(iso) ? 'bg-accent font-semibold text-on-accent' : 'hover:bg-line'} {iso === today ? 'underline underline-offset-4' : ''}"
										type="button"
										data-date={iso}
										tabindex={iso === cursor ? 0 : -1}
										disabled={!allowed(iso)}
										aria-label={fromISO(iso).toLocaleDateString(undefined, { dateStyle: 'full' })}
										aria-current={iso === today ? 'date' : undefined}
										onclick={() => pick(iso)}>{Number(iso.slice(8))}</button
									>
								{/if}
							</td>
						{/each}
					</tr>
				{/each}
			</tbody>
		</table>
		{#if range}
			<p class="mt-2 flex items-center gap-1.5 text-muted"><Icon name="info" size={14} />{start ? 'Now pick the last day.' : 'Pick the first day.'}</p>
			<div class="mt-2 flex max-w-64 flex-wrap gap-1">
				{#each PRESETS as [name, days]}<button class="btn min-h-9 px-2" type="button" onclick={() => preset(days)}>{name}</button>{/each}
			</div>
		{/if}
		<button class="btn mt-2 min-h-9 w-full" type="button" onclick={clear}>Clear</button>
	</div>
</div>

<style>
	/* Under the button where anchoring works; otherwise the popover's default centre. */
	@supports (position-area: bottom) {
		.calendar {
			inset: auto;
			margin: 4px 0;
			position-area: bottom span-right;
			position-try-fallbacks: flip-block, flip-inline, flip-block flip-inline;
		}
	}
</style>
