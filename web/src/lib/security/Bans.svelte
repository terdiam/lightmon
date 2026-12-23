<script>
	// What fail2ban does on every host that has it.
	import Badge from '../ui/Badge.svelte';
	import SidePanel from '../ui/SidePanel.svelte';
	import Table from '../ui/Table.svelte';
	import { fail2ban } from './severity.js';

	let { hosts } = $props();

	let selected = $state(null);
	const none = { name: '–', failing: 0, failed_total: 0, banned: 0, banned_total: 0, addresses: [] };
	// A host where it stopped has no jails, but has to be seen here.
	let rows = $derived(
		hosts
			.filter((h) => h.fail2ban)
			.flatMap((h) => (h.fail2ban.jails.length ? h.fail2ban.jails : [none]).map((jail) => ({ ...jail, id: `${h.id} ${jail.name}`, host: h.name, state: fail2ban(h) })))
	);
	const columns = [
		{ label: 'Host', value: (j) => j.host, filter: true },
		{ label: 'State', value: (j) => j.state.label, filter: true },
		{ label: 'Jail', value: (j) => j.name, filter: true },
		{ label: 'Banned now', value: (j) => j.banned },
		{ label: 'Banned in total', value: (j) => j.banned_total },
		{ label: 'Failed attempts now', value: (j) => j.failing },
		{ label: 'Failed attempts in total', value: (j) => j.failed_total },
		// Shown in the panel; here so that the search finds an address.
		{ label: 'Addresses', value: (j) => j.addresses.join(' ') }
	];
</script>

<Table label="fail2ban jails" {columns} {rows} empty={rows.length ? undefined : 'fail2ban is not installed on any host.'}>
	{#snippet row(j)}
		<td class="cell font-medium">{j.host}</td>
		<td class="cell"><Badge {...j.state} /></td>
		<td class="cell">{j.name}</td>
		<td class="cell tabular-nums">{j.banned}</td>
		<td class="cell tabular-nums">{j.banned_total}</td>
		<td class="cell tabular-nums">{j.failing}</td>
		<td class="cell tabular-nums">{j.failed_total}</td>
		<td class="cell">
			{#if j.addresses.length}
				<button class="cursor-pointer text-accent hover:underline pointer-coarse:min-h-11" type="button" onclick={() => (selected = j)}>{j.addresses[0]}{j.addresses.length > 1 ? ` and ${j.addresses.length - 1} more` : ''}</button>
			{:else}<span class="text-muted">None</span>{/if}
		</td>
	{/snippet}
</Table>
<p class="mt-3 text-sm text-muted">lightmon only watches. To lift a ban, run <code>fail2ban-client set JAIL unbanip ADDRESS</code> on the host.</p>

{#if selected}
	<SidePanel title="Banned by {selected.name} on {selected.host}" onclose={() => (selected = null)}>
		<ul class="divide-y divide-line border-y border-line text-sm tabular-nums">
			{#each selected.addresses as address (address)}<li class="py-2">{address}</li>{/each}
		</ul>
	</SidePanel>
{/if}
