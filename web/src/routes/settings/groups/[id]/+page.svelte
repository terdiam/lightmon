<script>
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { call } from '#lib/session.svelte.js';
	import GroupPanel from '#lib/GroupPanel.svelte';
	import Button from '#lib/ui/Button.svelte';
	import GroupTag from '#lib/ui/GroupTag.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import PickList from '#lib/ui/PickList.svelte';

	const id = Number(page.params.id);
	let group = $state(null);
	let hostOptions = $state([]);
	let userOptions = $state([]);
	let hosts = $state([]);
	let users = $state([]);
	let status = $state('');
	let problem = $state('');
	let busy = $state(false);
	let editing = $state(false);

	onMount(async () => {
		try {
			const [groups, allHosts, allUsers] = await Promise.all([call('groups'), call('hosts'), call('users')]);
			const names = new Map(groups.map((g) => [g.id, g.name]));
			hosts = allHosts.filter((h) => h.group_id === id).map((h) => h.id);
			users = allUsers.filter((u) => u.groups.includes(id)).map((u) => u.id);
			hostOptions = allHosts.map((h) => ({ value: h.id, label: h.name, hint: h.group_id && h.group_id !== id ? `now in ${names.get(h.group_id)}` : '' }));
			userOptions = allUsers.map((u) => ({ value: u.id, label: u.username, hint: u.role === 'admin' ? 'admin, sees every host' : u.role }));
			group = groups.find((g) => g.id === id);
			if (!group) problem = 'This group does not exist any more.';
		} catch (e) {
			problem = e.message;
		}
	});

	async function save(event) {
		event.preventDefault();
		status = problem = '';
		busy = true;
		try {
			await call('set_group_members', { id, hosts, users });
			hostOptions = hostOptions.map((h) => (hosts.includes(h.value) ? { ...h, hint: '' } : h));
			status = 'Saved.';
		} catch (e) {
			problem = e.message;
		}
		busy = false;
	}
</script>

<PageHeader title={group?.name ?? 'Host group'} subtitle="Which hosts are in this group, and who may see them." {status} {problem}>
	{#snippet lead()}{#if group}<GroupTag {group} tile label={false} />{/if}{/snippet}
	{#if group}<Button icon="edit" onclick={() => (editing = true)}>Edit name, icon and colour</Button>{/if}
	<a class="btn" href="/settings/groups">All groups</a>
</PageHeader>

{#if group}
	<form class="space-y-4" aria-label="Members of {group.name}" onsubmit={save}>
		<div class="grid items-start gap-6 lg:grid-cols-2">
			<PickList legend="Hosts" icon="server" hint="A host is in one group: choosing it here takes it out of its old one." options={hostOptions} bind:value={hosts} empty="No hosts yet." />
			<PickList legend="Users" icon="users" hint="They see the hosts chosen here, besides those of their other groups." options={userOptions} bind:value={users} />
		</div>
		<Button variant="primary" type="submit" icon="save" {busy}>Save group</Button>
	</form>
{/if}
{#if editing}
	<GroupPanel
		{group}
		ondone={async (done) => {
			group = (await call('groups')).find((g) => g.id === id);
			status = done;
		}}
		onclose={() => (editing = false)}
	/>
{/if}
