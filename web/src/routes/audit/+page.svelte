<script>
	import { onMount } from 'svelte';
	import { when } from '#lib/format.js';
	import { call } from '#lib/session.svelte.js';
	import DatePicker from '#lib/ui/DatePicker.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import Table from '#lib/ui/Table.svelte';
	import { toISO } from '#lib/ui/dates.js';

	let entries = $state([]);
	let error = $state('');
	let from = $state('');
	let to = $state('');
	const COLUMNS = [
		{ label: 'Time', value: (e) => e.time },
		{ label: 'User', value: (e) => e.username, filter: true },
		{ label: 'Action', value: (e) => e.action, filter: true },
		{ label: 'Detail', value: (e) => e.detail }
	];

	let found = $derived(
		entries.filter((e) => {
			const day = toISO(new Date(e.time * 1000));
			return !from || (day >= from && day <= to);
		})
	);

	onMount(async () => {
		try {
			entries = await call('audit');
		} catch (e) {
			error = e.message;
		}
	});
</script>

<PageHeader title="Audit log" subtitle="Searches the newest 200 entries." problem={error}>
	<DatePicker label="Dates" range bind:from bind:to />
</PageHeader>

<Table label="Audit log" columns={COLUMNS} rows={found} sort={{ key: 'Time', down: true }} sizes={[25, 10, 50]} empty="No entry matches. Change the search, dates or filters.">
	{#snippet row(entry)}
		<td class="cell tabular-nums">{when(entry.time)}</td>
		<td class="cell">{entry.username}</td>
		<td class="cell">{entry.action}</td>
		<td class="cell w-full whitespace-normal wrap-anywhere">{entry.detail}</td>
	{/snippet}
</Table>
