<script>
	import { onMount } from 'svelte';
	import GroupPanel from '#lib/GroupPanel.svelte';
	import { call } from '#lib/session.svelte.js';
	import Button from '#lib/ui/Button.svelte';
	import GroupTag from '#lib/ui/GroupTag.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import Table from '#lib/ui/Table.svelte';

	const COLUMNS = [
		{ label: 'Group', value: (g) => g.name },
		{ label: 'Hosts', value: (g) => g.hosts },
		{ label: 'Users', value: (g) => g.users },
		{ label: 'Actions' }
	];

	let groups = $state(null);
	/** `{ group? }` while the panel is open. */
	let panel = $state(null);
	let status = $state('');
	let problem = $state('');

	async function load(done = '') {
		groups = await call('groups');
		status = done;
	}
	onMount(() => load().catch((e) => (problem = e.message)));

	async function remove({ id, name, hosts, users }) {
		if (!confirm(`Delete group ${name}?\n\nHosts in it: ${hosts}. Users in it: ${users}. The hosts stay, but only admins see them until they get another group. Alert rules and maintenance windows for this group are deleted too.`)) return;
		status = problem = '';
		try {
			await call('delete_group', { id });
			await load('Group deleted.');
		} catch (e) {
			problem = e.message;
		}
	}
</script>

<PageHeader title="Host groups" subtitle="Operators and viewers see only the hosts in their groups. Open a group to choose its hosts and users." {status} {problem} />

{#if groups}
	<Table label="Host groups" columns={COLUMNS} rows={groups} sort={{ key: 'Group', down: false }} empty={groups.length ? undefined : 'No groups yet.'}>
		{#snippet actions()}<Button variant="primary" icon="plus" onclick={() => (panel = {})}>Add group</Button>{/snippet}
		{#snippet row(g)}
			<td class="cell w-full max-w-0 min-w-40"><a class="block font-medium hover:underline" href="/settings/groups/{g.id}"><GroupTag group={g} tile /></a></td>
			<td class="cell tabular-nums">{g.hosts}</td>
			<td class="cell tabular-nums">{g.users}</td>
			<td class="cell">
				<div class="flex justify-end gap-2">
					<Button icon="edit" aria-label="Edit group {g.name}" onclick={() => (panel = { group: g })}>Edit</Button>
					<Button variant="danger" icon="trash" aria-label="Delete group {g.name}" onclick={() => remove(g)} />
				</div>
			</td>
		{/snippet}
	</Table>
{:else if !problem}
	<p class="text-muted" role="status">Loading…</p>
{/if}
{#if panel}<GroupPanel group={panel.group} ondone={load} onclose={() => (panel = null)} />{/if}
