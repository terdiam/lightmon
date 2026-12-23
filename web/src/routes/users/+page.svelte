<script>
	import { onMount } from 'svelte';
	import { call, session } from '#lib/session.svelte.js';
	import Avatar from '#lib/ui/Avatar.svelte';
	import Badge from '#lib/ui/Badge.svelte';
	import Button from '#lib/ui/Button.svelte';
	import Field from '#lib/ui/Field.svelte';
	import GroupTag from '#lib/ui/GroupTag.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import PickList from '#lib/ui/PickList.svelte';
	import RadioGroup from '#lib/ui/RadioGroup.svelte';
	import SidePanel from '#lib/ui/SidePanel.svelte';
	import Table from '#lib/ui/Table.svelte';

	const ROLES = [
		{ value: 'viewer', label: 'Viewer', hint: 'Looks at their host groups.', icon: 'eye' },
		{ value: 'operator', label: 'Operator', hint: 'Also handles alerts.', icon: 'bell' },
		{ value: 'admin', label: 'Admin', hint: 'Everything, including users.', icon: 'shield' }
	];
	const role = (u) => ROLES.find((r) => r.value === u.role).label;
	const signIn = (u) => (u.sso ? 'Single sign-on' : u.mfa ? 'Second factor' : 'Password only');
	const isSelf = (u) => u.username === session.user.username;
	const COLUMNS = [
		{ label: 'User', value: (u) => u.username },
		{ label: 'Status', value: (u) => (u.disabled ? 'Inactive' : 'Active'), filter: true },
		{ label: 'Role', value: role, filter: true },
		{ label: 'Host groups', value: (u) => (u.role === 'admin' ? 'Every host' : groupsOf(u).map((g) => g.name).join(', ')) },
		{ label: 'Sign-in', value: signIn, filter: true },
		{ label: 'Actions' }
	];

	let users = $state(null);
	let groups = $state([]);
	/** The account in the panel; without `id` it is a new one. */
	let form = $state(null);
	let status = $state('');
	let problem = $state('');

	const groupsOf = (user) => groups.filter((g) => user.groups.includes(g.id));

	async function load(done = '') {
		[users, groups] = await Promise.all([call('users'), call('groups')]);
		status = done;
	}
	onMount(() => load().catch((e) => (problem = e.message)));

	const add = () => (form = { username: '', password: '', role: 'viewer', groups: [] });
	const edit = (user) => (form = { ...user, password: '' });

	async function save() {
		status = problem = '';
		const { id, username, password, role, disabled, groups } = form;
		if (id) {
			await call('update_user', { id, role, disabled, groups, password: password || null });
			return load(`Saved. ${username} has to sign in again.`);
		}
		await call('create_user', { username, password, role, groups }).catch((e) => {
			throw e.status === 409 ? new Error('This username is taken.') : e;
		});
		await load(`User ${username.trim()} added.`);
	}

	async function run(work, done) {
		status = problem = '';
		try {
			await work();
			await load(done);
		} catch (e) {
			problem = e.message;
		}
	}
	/** Groups and password stay as they are. */
	const update = ({ id, role, disabled }, change, done) => run(() => call('update_user', { id, role, disabled, ...change }), done);

	function setRole(user, select) {
		const next = select.value;
		// The row decides: it shows the new role once the server has it.
		select.value = user.role;
		const label = role({ role: next });
		const why = next === 'admin' ? ' They can then see every host and manage users.' : '';
		const sso = user.sso ? ' The sign-in provider sets it again at the next sign-in.' : '';
		if (confirm(`Make ${user.username} ${next === 'viewer' ? 'a' : 'an'} ${label.toLowerCase()}?${why}${sso}\n\nThey are signed out.`)) update(user, { role: next }, `${user.username} is now ${label.toLowerCase()}.`);
	}

	function toggle(user) {
		if (!user.disabled && !confirm(`Deactivate ${user.username}?\n\nThey are signed out and cannot sign in until you activate the account again.`)) return;
		update(user, { disabled: !user.disabled }, `${user.username} ${user.disabled ? 'activated' : 'deactivated'}.`);
	}

	const remove = (user) =>
		confirm(`Delete ${user.username} for good?\n\nThe account, its passkeys and its group memberships are removed. Its entries in the audit log and tokens it created stay.${user.sso ? '\n\nThis user comes from single sign-on and gets a new account at the next sign-in. To keep them out, deactivate the account instead.' : ''}`) &&
		run(() => call('delete_user', { id: user.id }), `${user.username} deleted.`);

	const resetFactor = (user) =>
		confirm(`Remove the authenticator app and passkeys of ${user.username}?`) && run(() => call('reset_mfa', { id: user.id }), 'Second factor removed.');
</script>

<PageHeader title="Users" subtitle={users ? `${users.length} accounts, ${users.filter((u) => u.role === 'admin' && !u.disabled).length} with admin access` : undefined} {status} {problem} />

{#if users}
	<Table label="Users" columns={COLUMNS} rows={users} sort={{ key: 'User', down: false }}>
		{#snippet actions()}<Button variant="primary" icon="plus" onclick={add}>Add user</Button>{/snippet}
		{#snippet row(user)}
			{const mine = $derived(groupsOf(user))}
			<td class="cell">
				<div class="flex items-center gap-3 font-medium"><Avatar name={user.username} src={user.avatar} size={32} />{user.username}{isSelf(user) ? ' (you)' : ''}</div>
			</td>
			<td class="cell"><Badge status={user.disabled ? 'off' : 'ok'} label={user.disabled ? 'Inactive' : 'Active'} /></td>
			<td class="cell">
				{#if isSelf(user)}{role(user)}{:else}
					<select class="field w-auto" aria-label="Role of {user.username}" value={user.role} onchange={(e) => setRole(user, e.currentTarget)}>
						{#each ROLES as { value, label } (value)}<option {value}>{label}</option>{/each}
					</select>
				{/if}
			</td>
			<td class="cell">
				{#if user.role === 'admin'}
					<span class="text-muted">Every host</span>
				{:else if mine.length}
					<div class="flex items-center gap-3">
						{#each mine.slice(0, 2) as group (group.id)}<GroupTag {group} class="max-w-48!" />{/each}
						{#if mine.length > 2}<span class="text-muted" title={mine.slice(2).map((g) => g.name).join(', ')}>and {mine.length - 2} more</span>{/if}
					</div>
				{:else}
					<span class="text-muted">None, sees no hosts</span>
				{/if}
			</td>
			<td class="cell">{signIn(user)}</td>
			<td class="cell">
				<div class="flex justify-end gap-2">
					{#if !isSelf(user)}
						{#if user.mfa}<Button variant="danger" onclick={() => resetFactor(user)}>Reset second factor</Button>{/if}
						<Button icon="edit" aria-label="Edit {user.username}" onclick={() => edit(user)}>Edit</Button>
						<Button aria-label="{user.disabled ? 'Activate' : 'Deactivate'} {user.username}" onclick={() => toggle(user)}>{user.disabled ? 'Activate' : 'Deactivate'}</Button>
						<Button variant="danger" icon="trash" aria-label="Delete {user.username}" onclick={() => remove(user)} />
					{:else}
						<a class="btn" href="/settings">Your settings</a>
					{/if}
				</div>
			</td>
		{/snippet}
	</Table>
{:else if !problem}
	<p class="text-muted" role="status">Loading…</p>
{/if}

{#if form}
	<SidePanel title={form.id ? `Edit ${form.username}` : 'Add user'} submit={form.id ? 'Save user' : 'Add user'} icon={form.id ? 'save' : 'plus'} onsubmit={save} onclose={() => (form = null)}>
		{#if !form.id}
			<Field label="Username" icon="user" autocomplete="off" autocapitalize="none" spellcheck="false" maxlength="64" required autofocus bind:value={form.username} />
			<Field label="Password" icon="key" type="password" autocomplete="new-password" minlength="12" hint="At least 12 characters." required bind:value={form.password} />
		{/if}
		<RadioGroup legend="Role" options={ROLES} bind:value={form.role} />
		{#if form.sso}<p class="text-sm text-muted">The sign-in provider sets the role again at the next sign-in.</p>{/if}
		{#if form.role === 'admin'}
			<p class="text-sm text-muted">Admins see every host, so they need no host groups.</p>
		{:else}
			<PickList legend="Host groups" icon="cluster" options={groups.map((group) => ({ value: group.id, label: group.name, group }))} bind:value={form.groups} empty="No groups yet. Add them under Settings, Host groups." />
		{/if}
		{#if form.id && !form.sso}
			<Field label="New password (optional)" icon="key" type="password" autocomplete="new-password" minlength="12" hint="At least 12 characters." bind:value={form.password} />
		{/if}
	</SidePanel>
{/if}
