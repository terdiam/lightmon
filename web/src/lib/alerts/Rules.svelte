<script>
	import { call } from '#lib/session.svelte.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Button from '#lib/ui/Button.svelte';
	import Checkbox from '#lib/ui/Checkbox.svelte';
	import Field from '#lib/ui/Field.svelte';
	import RadioGroup from '#lib/ui/RadioGroup.svelte';
	import Select from '#lib/ui/Select.svelte';
	import SidePanel from '#lib/ui/SidePanel.svelte';
	import Table from '#lib/ui/Table.svelte';
	import { STATUS } from '#lib/ui/status.js';
	import { METRICS, describe } from './metrics.js';

	/** Both do the work and reload the page's data; `commit` throws, `run` reports. */
	let { rules, channels, hosts, groups, run, commit } = $props();

	const SEVERITIES = [
		{ value: 'warn', label: 'Warning', hint: 'Should be looked at.', icon: 'warning' },
		{ value: 'crit', label: 'Critical', hint: 'Needs somebody now.', icon: 'critical' }
	];
	const WATCH = Object.entries(METRICS).map(([key, m]) => [key, m.name]);
	const start = () => ({
		id: null, name: '', enabled: true, severity: 'warn', metric: 'cpu_percent', above: 'above', threshold: 90,
		minutes: 5, only: '', scope: 'all', note: '', notify_resolved: true, all: true, channels: []
	});

	let form = $state(start());
	let open = $state(false);
	let known = $derived(METRICS[form.metric]);
	let scopes = $derived([['all', 'All hosts'], ...groups.map((g) => [`group:${g.id}`, `Group ${g.name}`]), ...hosts.map((h) => [`host:${h.id}`, h.name])]);

	function pick(metric) {
		const { above, threshold, minutes } = METRICS[metric];
		Object.assign(form, { metric, above: above ? 'above' : 'below', threshold, minutes });
	}

	function add() {
		form = start();
		open = true;
	}
	function edit(rule) {
		form = {
			...rule,
			above: rule.above ? 'above' : 'below',
			minutes: rule.for_seconds / 60,
			only: Object.entries(rule.labels).map(([k, v]) => `${k}=${v}`).join(', '),
			scope: rule.host_id ? `host:${rule.host_id}` : rule.group_id ? `group:${rule.group_id}` : 'all',
			all: rule.channels === null,
			channels: rule.channels ?? []
		};
		open = true;
	}

	const body = ({ id, name, enabled, severity, metric, above, threshold, minutes, only, scope, note, notify_resolved, all, channels }) => {
		const rule = {
			id, enabled, severity, metric, note, notify_resolved,
			above: above === 'above',
			threshold: Number(threshold),
			for_seconds: Math.round(minutes * 60),
			labels: Object.fromEntries(only.split(',').filter((p) => p.trim()).map((p) => [p.slice(0, p.indexOf('=')).trim(), p.slice(p.indexOf('=') + 1).trim()])),
			host_id: scope.startsWith('host:') ? Number(scope.slice(5)) : null,
			group_id: scope.startsWith('group:') ? Number(scope.slice(6)) : null,
			channels: all ? null : channels
		};
		return { ...rule, name: name.trim() || describe(rule).slice(0, 64) };
	};

	const save = () => commit(() => call('save_rule', body(form)), 'Rule saved.');
	const toggle = (rule) => run(() => call('save_rule', { ...rule, enabled: !rule.enabled }), rule.enabled ? 'Rule switched off.' : 'Rule switched on.');
	const remove = (rule) => confirm(`Delete the rule "${rule.name}"?`) && run(() => call('delete_rule', { id: rule.id }), 'Rule deleted.');
	const target = (rule) => hosts.find((h) => h.id === rule.host_id)?.name ?? groups.find((g) => g.id === rule.group_id)?.name ?? 'All hosts';
	const sendsTo = (rule) => (rule.channels === null ? 'every channel' : channels.filter((c) => rule.channels.includes(c.id)).map((c) => c.name).join(', ') || 'nobody');
	const COLUMNS = [
		{ label: 'Rule', value: (r) => `${r.name} ${describe(r)}` },
		{ label: 'Status', value: (r) => (r.firing ? 'Firing' : r.enabled ? 'On' : 'Off'), filter: true },
		{ label: 'Severity', value: (r) => STATUS[r.severity].label, filter: true },
		{ label: 'Hosts', value: target, filter: true },
		{ label: 'Sends to', value: sendsTo },
		{ label: 'Actions' }
	];
</script>

<Table label="Rules" columns={COLUMNS} rows={rules} empty={rules.length ? undefined : 'No rules, so nothing is reported.'}>
	{#snippet actions()}<Button variant="primary" icon="plus" onclick={add}>Add rule</Button>{/snippet}
	{#snippet row(rule)}
		<td class="cell min-w-64 whitespace-normal"><span class="font-medium">{rule.name}</span>{#if describe(rule) !== rule.name}<span class="block text-xs text-muted">{describe(rule)}</span>{/if}</td>
		<td class="cell">
			<!-- The rule itself decides: after a failed save the box goes back. -->
			<label class="flex min-h-9 cursor-pointer items-center gap-2">
				<input type="checkbox" aria-label="{rule.name} is on" checked={rule.enabled} onchange={(e) => ((e.currentTarget.checked = rule.enabled), toggle(rule))} />
				{rule.enabled ? 'On' : 'Off'}{#if rule.firing}<span class="text-danger">{rule.firing} open</span>{/if}
			</label>
		</td>
		<td class="cell"><Badge status={rule.enabled ? rule.severity : 'off'} label={STATUS[rule.severity].label} /></td>
		<td class="cell">{target(rule)}</td>
		<td class="cell">{sendsTo(rule)}</td>
		<td class="cell">
			<div class="flex justify-end gap-2">
				<Button icon="edit" aria-label="Edit rule {rule.name}" onclick={() => edit(rule)}>Edit</Button>
				<Button variant="danger" icon="trash" aria-label="Delete rule {rule.name}" onclick={() => remove(rule)} />
			</div>
		</td>
	{/snippet}
</Table>

{#if open}
	<SidePanel title={form.id ? 'Edit rule' : 'Add rule'} submit={form.id ? 'Save rule' : 'Add rule'} icon={form.id ? 'save' : 'plus'} onsubmit={save} onclose={() => (open = false)}>
		<div class="grid items-start gap-3 sm:grid-cols-2">
			<Select label="Watch" icon="search" options={form.metric in METRICS ? WATCH : [[form.metric, form.metric], ...WATCH]} bind:value={() => form.metric, pick} />
			{#if !known?.state}
				<Select label="Condition" options={[['above', 'Above'], ['below', 'Below']]} bind:value={form.above} />
				<Field label="Threshold{known?.unit ? ` (${known.unit})` : ''}" type="number" step="any" required bind:value={form.threshold} />
			{/if}
			<Field label="For at least (minutes)" icon="clock" type="number" min="0" max="1440" step="any" required bind:value={form.minutes} />
			<Select label="Hosts" icon="server" options={scopes} bind:value={form.scope} />
			<Field label="Only where (optional)" placeholder="mount=/data" pattern="\s*\w+=[^,]+(,\s*\w+=[^,]+)*\s*" title="Like mount=/data or service=nginx" bind:value={form.only} />
			<Field label="Name (optional)" icon="bell" maxlength="64" class="sm:col-span-2" bind:value={form.name} placeholder={describe(body({ ...form, name: 'x' }))} />
		</div>
		<RadioGroup legend="Severity" options={SEVERITIES} bind:value={form.severity} />
		<fieldset class="flex flex-wrap items-center gap-x-5 text-sm">
			<legend class="font-medium">Send to</legend>
			<Checkbox label="Every channel" bind:checked={form.all} />
			{#if !form.all}
				{#each channels as channel (channel.id)}
					<label class="flex min-h-9 items-center gap-2"><input type="checkbox" value={channel.id} bind:group={form.channels} />{channel.name}</label>
				{:else}
					<span class="text-muted">There are no channels yet.</span>
				{/each}
			{/if}
		</fieldset>
		<Field label="What to do when it fires" type="textarea" maxlength="280" hint="Shown in the message." bind:value={form.note} />
		<Checkbox label="Also tell when it is over" bind:checked={form.notify_resolved} />
	</SidePanel>
{/if}
