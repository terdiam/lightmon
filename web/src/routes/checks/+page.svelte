<script>
	import { onMount } from 'svelte';
	import { KINDS, checkState, daysLeft, milliseconds, timeline, uptimePercent } from '#lib/checks.js';
	import { percent } from '#lib/format.js';
	import { call, isAdmin } from '#lib/session.svelte.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Button from '#lib/ui/Button.svelte';
	import Field from '#lib/ui/Field.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import RadioGroup from '#lib/ui/RadioGroup.svelte';
	import Segmented from '#lib/ui/Segmented.svelte';
	import Select from '#lib/ui/Select.svelte';
	import SidePanel from '#lib/ui/SidePanel.svelte';
	import Table from '#lib/ui/Table.svelte';
	import Timeline from '#lib/ui/Timeline.svelte';

	const CHOICES = [
		{ value: 'http', label: 'HTTP or HTTPS', hint: 'A website or an API answers without an error. Watches the certificate too.', icon: 'globe' },
		{ value: 'tcp', label: 'TCP port', hint: 'A service such as a database accepts connections.', icon: 'network' },
		{ value: 'ping', label: 'Ping', hint: 'A machine replies: how fast, and how many pings get lost.', icon: 'gauge' }
	];
	const ADDRESS = {
		http: ['https://example.com/health', 'The whole address, without a user or password: everybody who sees the host sees it.', 'https?://\\S+'],
		tcp: ['127.0.0.1:5432', 'Host and port. 127.0.0.1 is the machine that checks.', '\\S+:[0-9]+'],
		ping: ['192.168.1.1', 'A name or an IP address, without a port.', '[^\\s/]+']
	};

	let checks = $state(null);
	let history = $state(null);
	let range = $state('1h');
	let hosts = $state([]);
	let groups = $state([]);
	let form = $state(null);
	let status = $state('');
	let problem = $state('');

	const pastOf = (check, { host_id }) => history.series.find((s) => s.host_id === host_id && s.check === check.name)?.points;
	// One row for each host that checks an address.
	let rows = $derived((history ? (checks ?? []) : []).flatMap((check) => (check.results.length ? check.results : [{}]).map((result) => ({ check, ...result, past: timeline(history, pastOf(check, result)) }))));
	let failing = $derived(rows.filter((r) => r.online && r.status === 'crit').length);
	let scopes = $derived([
		['all', 'All hosts'],
		...groups.map((g) => [`group:${g.id}`, `Group ${g.name}`]),
		...hosts.filter((h) => h.os !== 'Kubernetes').map((h) => [`host:${h.id}`, h.name])
	]);

	const shown = (r) => (r.host_id ? checkState(r, r.online) : ['off', 'No host']);
	const COLUMNS = [
		{ label: 'Check', value: (r) => `${r.check.name} ${r.check.address}` },
		{ label: 'State', value: (r) => shown(r)[1], filter: true },
		{ label: 'History', value: (r) => r.past.uptime },
		{ label: 'Uptime', value: (r) => r.past.uptime },
		{ label: 'Checked from', value: (r) => r.host ?? '–', filter: true },
		{ label: 'Type', value: (r) => KINDS[r.check.kind], filter: true },
		{ label: 'Time', value: (r) => r.ms },
		{ label: 'Lost', value: (r) => r.loss_percent },
		{ label: 'Certificate', value: (r) => r.certificate_days },
		{ label: 'Answer', value: (r) => r.detail ?? '' }
	];

	async function load(done) {
		checks = await call('checks');
		if (done !== undefined) status = done;
		problem = '';
	}
	onMount(() => {
		const refresh = () => load().catch((e) => (problem = e.message));
		refresh();
		if (isAdmin()) Promise.all([call('hosts'), call('groups')]).then(([h, g]) => ((hosts = h), (groups = g)), (e) => (problem = e.message));
		const timer = setInterval(refresh, 10_000);
		return () => clearInterval(timer);
	});

	$effect(() => {
		const selected = range;
		let gone = false;
		const refresh = () => call('check_history', { range: selected, host_id: null }).then((found) => gone || (history = found), (e) => (problem = e.message));
		refresh();
		const timer = setInterval(refresh, 60_000);
		return () => ((gone = true), clearInterval(timer));
	});

	const add = () => (form = { id: null, kind: 'http', name: '', address: '', scope: 'all' });
	const edit = ({ id, kind, name, address, host_id, group_id }) =>
		(form = { id, kind, name, address, scope: host_id ? `host:${host_id}` : group_id ? `group:${group_id}` : 'all' });

	async function save() {
		const { id, kind, address, scope } = form;
		try {
			await call('save_check', {
				id, kind, address,
				name: form.name.trim() || address.trim().slice(0, 64),
				host_id: scope.startsWith('host:') ? Number(scope.slice(5)) : null,
				group_id: scope.startsWith('group:') ? Number(scope.slice(6)) : null
			});
		} catch (e) {
			if (e.status === 409) throw new Error('Another check has this name.');
			if (e.status === 422) throw new Error('Not an address for this type of check, or there are 100 checks already.');
			throw e;
		}
		await load('Check saved. The first answer comes within half a minute.');
	}

	async function remove({ id, name }) {
		if (!confirm(`Delete the check "${name}"? Every host stops checking it.`)) return;
		status = problem = '';
		try {
			await call('delete_check', { id });
			await load('Check deleted.');
		} catch (e) {
			problem = e.message;
		}
	}
</script>

<PageHeader
	title="Checks"
	subtitle={rows.length && failing ? `${failing} failing` : 'Websites, APIs, ports and machines that your hosts try to reach every minute.'}
	{status}
	{problem}
>
	<Segmented label="Time range" options={['1h', '24h', '7d', '30d', '1y']} bind:value={range} />
</PageHeader>

{#if checks && history}
	<Table label="Checks" columns={isAdmin() ? [...COLUMNS, { label: 'Actions' }] : COLUMNS} {rows} sort={{ key: 'Check', down: false }} empty={checks.length ? undefined : 'Nothing is checked yet.'}>
		{#snippet actions()}{#if isAdmin()}<Button variant="primary" icon="plus" onclick={add}>Add check</Button>{/if}{/snippet}
		{#snippet row(r)}
			{const state = $derived(shown(r))}
			<td class="cell max-w-80 min-w-48">
				<span class="block truncate font-medium" title={r.check.name}>{r.check.name}</span>
				{#if r.check.name !== r.check.address}<span class="block truncate text-xs text-muted" title={r.check.address}>{r.check.address}</span>{/if}
				<!-- Its column is out of sight on a phone. -->
				<div class="mt-2 sm:hidden"><Timeline label={r.check.name} bars={r.past.bars} now={r.past.now} /></div>
			</td>
			<td class="cell"><Badge status={state[0]} label={state[1]} /></td>
			<td class="cell"><Timeline label="{r.check.name} from {r.host ?? 'no host'}" bars={r.past.bars} now={r.past.now} /></td>
			<td class="cell tabular-nums">{uptimePercent(r.past.uptime)}</td>
			<td class="cell">{#if r.host_id}<a class="hover:underline" href="/host/{r.host_id}#web">{r.host}</a>{:else}–{/if}</td>
			<td class="cell">{KINDS[r.check.kind]}</td>
			<td class="cell tabular-nums">{milliseconds(r.ms)}</td>
			<td class="cell tabular-nums">{percent(r.loss_percent)}</td>
			<td class="cell tabular-nums">{daysLeft(r.certificate_days)}</td>
			<td class="cell max-w-96 truncate text-muted" title={r.detail}>{r.detail ?? '–'}</td>
			{#if isAdmin()}
				<td class="cell">
					<div class="flex justify-end gap-2">
						<Button icon="edit" aria-label="Edit check {r.check.name}" onclick={() => edit(r.check)}>Edit</Button>
						<Button variant="danger" icon="trash" aria-label="Delete check {r.check.name}" onclick={() => remove(r.check)} />
					</div>
				</td>
			{/if}
		{/snippet}
	</Table>
{:else if !problem}
	<p class="text-muted" role="status">Loading…</p>
{/if}

{#if form}
	{@const [placeholder, hint, pattern] = ADDRESS[form.kind]}
	<SidePanel title={form.id ? 'Edit check' : 'Add check'} submit={form.id ? 'Save check' : 'Add check'} icon={form.id ? 'save' : 'plus'} onsubmit={save} onclose={() => (form = null)}>
		<RadioGroup legend="Type" options={CHOICES} bind:value={form.kind} />
		<Field label="Address" icon="globe" required maxlength="500" {placeholder} {hint} {pattern} title={hint} inputmode="url" autocapitalize="none" autocorrect="off" spellcheck="false" autocomplete="off" bind:value={form.address} />
		<Field label="Name (optional)" maxlength="64" autocomplete="off" hint="Shown in charts and alerts. Without one, the address is." bind:value={form.name} />
		<Select label="Checked from" icon="server" options={scopes} hint="These machines connect to the address themselves, so it can be one that only they reach." bind:value={form.scope} />
	</SidePanel>
{/if}
