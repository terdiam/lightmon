<script>
	// Which anomalies become alerts, and where those go.
	import { call } from '#lib/session.svelte.js';
	import Button from '#lib/ui/Button.svelte';
	import Card from '#lib/ui/Card.svelte';
	import Checkbox from '#lib/ui/Checkbox.svelte';
	import Field from '#lib/ui/Field.svelte';
	import RadioGroup from '#lib/ui/RadioGroup.svelte';

	/** `run(work, done)` does the work, reloads the page's data and reports. */
	let { settings, channels, run } = $props();

	const LEVELS = [
		{ value: 'crit', label: 'Critical only', hint: 'Recommended.', icon: 'critical' },
		{ value: 'warn', label: 'Warning and up', hint: 'Every anomaly.', icon: 'warning' }
	];
	const KINDS = [['metric', 'Metrics'], ['log', 'Logs'], ['security', 'Security'], ['forecast', 'Forecast']];

	let form = $derived({ ...settings, all: settings.channels == null, channels: settings.channels ?? [] });

	function save(event) {
		event.preventDefault();
		const { all, ...rest } = form;
		run(() => call('set_anomaly_settings', { ...rest, channels: all ? null : rest.channels }), 'Anomaly alerts saved.');
	}
</script>

<Card title="Alerts from anomalies" icon="anomaly">
	<form class="space-y-4" onsubmit={save}>
		<Checkbox label="Turn anomalies into alerts" hint="No rule needed: the server compares with past weeks." bind:checked={form.alerts} />
		<fieldset class="space-y-4 disabled:opacity-50" disabled={!form.alerts}>
			<RadioGroup legend="Lowest severity to send" options={LEVELS} bind:value={form.severity} />
			<fieldset class="flex flex-wrap gap-x-5 text-sm">
				<legend class="font-medium">Kinds</legend>
				{#each KINDS as [value, label] (value)}
					<label class="flex min-h-9 items-center gap-2"><input type="checkbox" {value} bind:group={form.kinds} /> {label}</label>
				{/each}
			</fieldset>
			<fieldset class="flex flex-wrap gap-x-5 text-sm">
				<legend class="font-medium">Send to</legend>
				<label class="flex min-h-9 items-center gap-2"><input type="checkbox" bind:checked={form.all} /> Every channel</label>
				{#if !form.all}
					{#each channels as channel (channel.id)}
						<label class="flex min-h-9 items-center gap-2 {channel.enabled ? '' : 'text-muted'}">
							<input type="checkbox" value={channel.id} bind:group={form.channels} />
							{channel.name}{channel.enabled ? '' : ' (off)'}
						</label>
					{/each}
				{/if}
			</fieldset>
			<Field label="Wait before sending (minutes)" icon="clock" type="number" min="0" max="60" hint="Short spikes that go away are not sent." required bind:value={form.wait_minutes} />
			<Checkbox label="Tell me when it is normal again" bind:checked={form.recover} />
		</fieldset>
		<Button variant="primary" type="submit" icon="save">Save</Button>
	</form>
</Card>
