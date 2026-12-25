<script>
	import { onMount } from 'svelte';
	import { percent, when } from '#lib/format.js';
	import Overview from '#lib/host/Overview.svelte';
	import HostList from '#lib/ui/HostList.svelte';
	import HostUnit from '#lib/ui/HostUnit.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import { call, isAdmin } from '#lib/session.svelte.js';

	let hosts = $state(null);
	let groups = $state([]);
	let error = $state('');

	const top = (share) =>
		(hosts ?? []).filter((h) => h.online && share(h) != null).sort((a, b) => share(b) - share(a)).slice(0, 5)
			.map((h) => ({ key: h.id, label: h.name, value: share(h), text: percent(share(h)), href: `/host/${h.id}` }));
	let tops = $derived([
		['Top hosts by CPU', top((h) => h.cpu)],
		['Top hosts by memory', top((h) => (h.memory_total ? (h.memory_used / h.memory_total) * 100 : null))]
	]);

	async function load() {
		try {
			[hosts, groups] = await Promise.all([call('hosts'), call('groups')]);
			error = '';
		} catch (e) {
			error = e.message;
		}
	}

	onMount(() => {
		load();
		const timer = setInterval(load, 10_000);
		return () => clearInterval(timer);
	});

	async function setGroup(host, value) {
		await call('set_host_group', { host_id: host.id, group_id: value ? Number(value) : null });
		await load();
	}

	async function remove(host) {
		if (!confirm(`Delete ${host.name}? Its agent is revoked and its history is removed.`)) return;
		await call('delete_host', { host_id: host.id });
		await load();
	}
</script>

<PageHeader title="Hosts" subtitle={hosts ? `${hosts.filter((h) => h.online).length} of ${hosts.length} online` : undefined} problem={error} />

{#if hosts?.length === 0}
	<p class="card text-muted">
		No hosts to show.
		{#if isAdmin()}<a class="text-accent hover:underline" href="/settings/tokens">Create a token to add one.</a>{:else}Ask an admin to give you a host group.{/if}
	</p>
{:else if hosts}
	<Overview {tops} />
	<HostList menu={isAdmin()}>
		{#each hosts as host (host.id)}
			{#snippet actions()}
				<p class="text-xs text-muted">Last seen {when(host.last_seen)}</p>
				<label class="flex flex-col gap-1 text-sm font-medium">
					Group
					<select class="field" value={host.group_id ?? ''} onchange={(e) => setGroup(host, e.currentTarget.value)}>
						<option value="">Admins only</option>
						{#each groups as group (group.id)}<option value={group.id}>{group.name}</option>{/each}
					</select>
				</label>
				<button class="btn w-full text-danger" type="button" onclick={() => remove(host)}>Delete host</button>
			{/snippet}
			<HostUnit {host} href="/host/{host.id}" menu={isAdmin() ? actions : undefined} group={groups.find((g) => g.id === host.group_id)} />
		{/each}
	</HostList>
{/if}
