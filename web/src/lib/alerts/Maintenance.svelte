<script>
	// Planned maintenance and other silences.
	import { call, isAdmin, session } from '#lib/session.svelte.js';
	import { when } from '#lib/format.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Button from '#lib/ui/Button.svelte';
	import Field from '#lib/ui/Field.svelte';
	import Select from '#lib/ui/Select.svelte';
	import SidePanel from '#lib/ui/SidePanel.svelte';
	import Table from '#lib/ui/Table.svelte';

	/** Both do the work and reload the page's data; `commit` throws, `run` reports. */
	let { silences, hosts, groups, run, commit } = $props();

	const REPEAT = [['none', 'Once'], ['daily', 'Every day'], ['weekly', 'Every week']];
	/** For `datetime-local`, which has no zone: local time. */
	const local = (ms) => new Date(ms - new Date(ms).getTimezoneOffset() * 60_000).toISOString().slice(0, 16);

	const blank = () => ({ scope: '', starts: local(Date.now()), ends: local(Date.now() + 3600_000), repeat: 'none', reason: '' });
	let form = $state(blank());
	let open = $state(false);
	let problem = $derived(form.ends <= form.starts ? 'The end has to be after the start.' : '');
	let scopes = $derived([
		...(isAdmin() ? [['all', 'All hosts'], ...groups.map((g) => [`group:${g.id}`, `Group ${g.name}`])] : []),
		...hosts.map((h) => [`host:${h.id}`, h.name])
	]);
	let scope = $derived(form.scope || scopes[0]?.[0]);

	function save() {
		if (problem) throw new Error(problem);
		return commit(
			() => call('create_silence', {
				host_id: scope.startsWith('host:') ? Number(scope.slice(5)) : null,
				group_id: scope.startsWith('group:') ? Number(scope.slice(6)) : null,
				rule_id: null,
				starts: Math.floor(new Date(form.starts) / 1000),
				ends: Math.floor(new Date(form.ends) / 1000),
				repeat: form.repeat,
				reason: form.reason
			}),
			'Maintenance planned.'
		);
	}
	const about = (s) => [s.host ?? (s.group ? `Group ${s.group}` : 'All hosts'), s.rule].filter(Boolean).join(': ');
	const repeats = Object.fromEntries(REPEAT);
	const mayPlan = $derived(session.user.role !== 'viewer');
	const COLUMNS = [
		{ label: 'For', value: about },
		{ label: 'Status', value: (s) => (s.active ? 'Active' : 'Planned'), filter: true },
		{ label: 'From', value: (s) => s.starts },
		{ label: 'Until', value: (s) => s.ends },
		{ label: 'Repeat', value: (s) => repeats[s.repeat], filter: true },
		{ label: 'Reason', value: (s) => s.reason },
		{ label: 'By', value: (s) => s.created_by },
		{ label: 'Actions' }
	];
</script>

<p class="text-sm text-muted">During maintenance, alerts are still recorded and shown, but no messages are sent.</p>
<Table label="Maintenance" columns={COLUMNS} rows={silences} empty={silences.length ? undefined : 'Nothing is silenced.'}>
	{#snippet actions()}
		{#if mayPlan && scopes.length}<Button variant="primary" icon="plus" onclick={() => ((form = blank()), (open = true))}>Plan maintenance</Button>{/if}
	{/snippet}
	{#snippet row(silence)}
		<td class="cell font-medium">{about(silence)}</td>
		<td class="cell"><Badge status={silence.active ? 'warn' : 'off'} label={silence.active ? 'Active' : 'Planned'} /></td>
		<td class="cell tabular-nums">{when(silence.starts)}</td>
		<td class="cell tabular-nums">{when(silence.ends)}</td>
		<td class="cell">{repeats[silence.repeat]}</td>
		<td class="cell min-w-40 whitespace-normal wrap-anywhere">{silence.reason || '–'}</td>
		<td class="cell">{silence.created_by}</td>
		<td class="cell text-right">
			{#if mayPlan}<Button variant="danger" icon="trash" aria-label="End silence of {about(silence)}" onclick={() => run(() => call('delete_silence', { id: silence.id }), 'Silence ended.')} />{/if}
		</td>
	{/snippet}
</Table>

{#if open}
	<SidePanel title="Plan maintenance" submit="Plan maintenance" onsubmit={save} onclose={() => (open = false)}>
		<div class="grid items-start gap-4 sm:grid-cols-2">
			<Select label="Hosts" icon="server" class="sm:col-span-2" options={scopes} bind:value={() => scope, (v) => (form.scope = v)} />
			<Field label="From" type="datetime-local" required bind:value={form.starts} />
			<Field label="Until" type="datetime-local" required error={problem} bind:value={form.ends} />
			<Select label="Repeat" class="sm:col-span-2" options={REPEAT} bind:value={form.repeat} />
			<Field label="Reason" maxlength="280" class="sm:col-span-2" bind:value={form.reason} />
		</div>
	</SidePanel>
{/if}
