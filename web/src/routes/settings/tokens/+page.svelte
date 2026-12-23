<script>
	import { onMount } from 'svelte';
	import { when } from '#lib/format.js';
	import { call } from '#lib/session.svelte.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Button from '#lib/ui/Button.svelte';
	import DatePicker from '#lib/ui/DatePicker.svelte';
	import Field from '#lib/ui/Field.svelte';
	import GroupTag from '#lib/ui/GroupTag.svelte';
	import Icon from '#lib/ui/Icon.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import RadioGroup from '#lib/ui/RadioGroup.svelte';
	import SecretCommand from '#lib/ui/SecretCommand.svelte';
	import Select from '#lib/ui/Select.svelte';
	import SidePanel from '#lib/ui/SidePanel.svelte';
	import Table from '#lib/ui/Table.svelte';
	import { fromISO, toISO } from '#lib/ui/dates.js';

	const LOCAL = ['localhost', '127.0.0.1', '[::1]'].includes(location.hostname);
	const KINDS = [
		{ value: 'host', label: 'Server', hint: 'A Linux machine with systemd.', icon: 'server' },
		{ value: 'cluster', label: 'Kubernetes cluster', hint: 'All its nodes, and the cluster itself.', icon: 'cluster' }
	];
	const USES = [
		{ value: false, label: 'Single use', hint: 'Lets one server in, then it is spent.', icon: 'key' },
		{ value: true, label: 'Reusable', hint: 'Lets any number of servers in, until it expires or you revoke it.', icon: 'users' }
	];
	const EXPIRY = [['3600', 'In 1 hour'], ['86400', 'In 24 hours'], ['604800', 'In 7 days'], ['2592000', 'In 30 days'], ['date', 'On a date'], ['never', 'Never']];
	const STATES = { active: ['ok', 'Active'], used: ['off', 'Used'], expired: ['off', 'Expired'], revoked: ['off', 'Revoked'] };
	const target = (t) => (t.kind === 'cluster' ? `Cluster ${t.cluster ?? ''}`.trim() : 'Server');
	const COLUMNS = [
		{ label: 'Token', value: (t) => t.prefix },
		{ label: 'Status', value: (t) => STATES[t.status][1], filter: true },
		{ label: 'For', value: target, filter: true },
		{ label: 'Host group', value: (t) => t.group ?? '–', filter: true },
		{ label: 'Use', value: (t) => (t.reusable ? 'Reusable' : 'Single use'), filter: true },
		{ label: 'Expires', value: (t) => t.expires ?? Infinity },
		{ label: 'Created', value: (t) => t.created }
	];

	let groups = $state([]);
	let clusters = $state([]);
	let tokens = $state(null);
	let made = $state(null);
	let status = $state('');
	let problem = $state('');
	let open = $state(false);

	let kind = $state('host');
	let cluster = $state('');
	let group = $state(null);
	let reusable = $state(false);
	let expiry = $state('3600');
	let date = $state('');

	const loadTokens = async () => (tokens = await call('tokens'));
	onMount(async () => {
		try {
			const [allGroups, hosts] = await Promise.all([call('groups'), call('hosts'), loadTokens()]);
			groups = allGroups;
			clusters = [...new Set(hosts.filter((h) => h.os === 'Kubernetes').map((h) => h.name))];
		} catch (e) {
			problem = e.message;
		}
	});

	function setKind(next) {
		kind = next;
		// Nodes join a cluster months later, too.
		expiry = next === 'cluster' ? 'never' : '3600';
	}

	function validFor() {
		if (expiry === 'never') return null;
		if (expiry !== 'date') return Number(expiry);
		if (!date) throw new Error('Pick the date the token expires.');
		const end = fromISO(date);
		end.setHours(23, 59, 59);
		const seconds = Math.floor((end - Date.now()) / 1000);
		if (seconds < 300) throw new Error('Pick a later date: a token is valid for at least 5 minutes.');
		return seconds;
	}

	const command = ({ kind, server_key: key, token }) =>
		kind === 'cluster'
			? `kubectl apply -f kubernetes.yml
kubectl -n lightmon create secret generic lightmon-agent --from-literal=LIGHTMON_SERVER_URL=${location.origin} --from-literal=LIGHTMON_SERVER_KEY=${key} --from-literal=LIGHTMON_ENROLL_TOKEN=${token}`
			: `curl -fsSL ${location.origin}/install.sh | sudo sh -s -- ${location.origin} ${key} ${token}`;

	function start() {
		made = null;
		open = true;
	}

	async function create() {
		status = problem = '';
		const own = kind === 'cluster';
		const answer = await call('create_token', { cluster: own ? cluster : null, group_id: group, reusable: own || reusable, valid_s: validFor() });
		made = { ...answer, kind };
		await loadTokens();
		// Stays open: it now shows the command.
		return false;
	}

	async function revoke(t) {
		if (!confirm(`Revoke token ${t.prefix}…? Nothing can join with it any more. Hosts that joined stay.`)) return;
		status = problem = '';
		try {
			await call('revoke_token', { id: t.id });
			await loadTokens();
			status = 'Token revoked.';
		} catch (e) {
			problem = e.message;
		}
	}
</script>

<PageHeader title="Tokens" subtitle="A token lets a server or a cluster join. It decides which group its hosts go to." {status} {problem} />

{#if tokens}
	<Table label="Tokens" columns={COLUMNS} rows={tokens} sort={{ key: 'Created', down: true }} empty={tokens.length ? undefined : 'No token yet.'}>
		{#snippet actions()}<Button variant="primary" icon="plus" onclick={start}>Create token</Button>{/snippet}
		{#snippet row(t)}
			{const group = $derived(groups.find((g) => g.name === t.group))}
			<td class="cell font-mono">{t.prefix ? `${t.prefix}…` : '–'}</td>
			<td class="cell"><Badge status={STATES[t.status][0]} label={STATES[t.status][1]} /></td>
			<td class="cell">{target(t)}</td>
			<td class="cell">{#if group}<GroupTag {group} />{:else}{t.group ?? '–'}{/if}</td>
			<td class="cell">{t.reusable ? 'Reusable' : 'Single use'}<span class="block text-xs text-muted">{t.uses ? `${t.uses} joined, last ${when(t.used)}` : 'nobody joined'}</span></td>
			<td class="cell tabular-nums">{t.expires ? when(t.expires) : 'Never'}</td>
			<td class="cell tabular-nums">{when(t.created)}{#if t.created_by}<span class="block text-xs text-muted">by {t.created_by}</span>{/if}</td>
			<td class="cell text-right">
				{#if t.status === 'active'}<Button variant="danger" icon="trash" aria-label="Revoke token {t.prefix}" onclick={() => revoke(t)}>Revoke</Button>{/if}
			</td>
		{/snippet}
	</Table>
{/if}
{#if open}
	<SidePanel title={made ? 'Token created' : 'Create token'} submit={made ? undefined : 'Create token'} icon="plus" onsubmit={create} onclose={() => (open = false)}>
		{#if made}
			<p class="text-sm">
				{#if made.kind === 'cluster'}
					Run where <code>kubectl</code> reaches the cluster, with <code>deploy/kubernetes.yml</code> at hand.
				{:else}
					Run on the Linux server to monitor. It downloads the agent from here and starts it as a service.
				{/if}
				<strong>The token is not shown again after you close this.</strong>
			</p>
			{#key made.token}<SecretCommand text={command(made)} secret={made.token} />{/key}
			{#if LOCAL}
				<p class="flex gap-2 text-sm text-warn"><Icon name="warning" size={16} class="mt-0.5" /><span>{location.origin} only works on this computer. For other servers, open lightmon at its https:// address and create the token there.</span></p>
			{/if}
		{:else}
			<RadioGroup legend="For" options={KINDS} bind:value={() => kind, setKind} />
			{#if kind === 'host'}
				<RadioGroup legend="Use" options={USES} bind:value={reusable} />
			{/if}
			<div class="grid items-start gap-4 sm:grid-cols-2">
				{#if kind === 'cluster'}
					<Field label="Cluster name" icon="cluster" list="clusters" maxlength="64" autocomplete="off" hint="How the cluster is called here. Choose one you have, or type a new name." required bind:value={cluster} />
					<datalist id="clusters">{#each clusters as name (name)}<option value={name}></option>{/each}</datalist>
				{/if}
				<Select label="Host group" icon="users" options={[[null, 'None, only admins see it'], ...groups.map((g) => [g.id, g.name])]} bind:value={group} />
				<Select label="Expires" icon="clock" options={EXPIRY} hint={kind === 'cluster' && expiry !== 'never' ? 'Nodes added after that cannot join.' : ''} bind:value={expiry} />
				{#if expiry === 'date'}<DatePicker label="Last day" min={toISO(new Date())} bind:value={date} />{/if}
			</div>
			{#if kind === 'cluster'}
				<p class="flex gap-2 text-sm text-muted"><Icon name="info" size={16} class="mt-0.5" /><span>Every node joins with the same token, so it is always reusable.</span></p>
			{:else if reusable && expiry === 'never'}
				<p class="flex gap-2 text-sm text-warn"><Icon name="warning" size={16} class="mt-0.5" /><span>Whoever gets hold of this token can add hosts until you revoke it.</span></p>
			{/if}
		{/if}
	</SidePanel>
{/if}
