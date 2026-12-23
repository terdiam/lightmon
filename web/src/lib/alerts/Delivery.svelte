<script>
	// When messages are sent, repeated and held back.
	import { call } from '#lib/session.svelte.js';
	import Button from '#lib/ui/Button.svelte';
	import Card from '#lib/ui/Card.svelte';
	import Checkbox from '#lib/ui/Checkbox.svelte';
	import Field from '#lib/ui/Field.svelte';
	import Select from '#lib/ui/Select.svelte';

	/** `run(work, done)` does the work, reloads the page's data and reports. */
	let { settings, channels, run } = $props();

	const REPEAT = [['0', 'Never'], ['15', 'Every 15 minutes'], ['30', 'Every 30 minutes'], ['60', 'Every hour'], ['240', 'Every 4 hours']];
	const HERE = Intl.DateTimeFormat().resolvedOptions().timeZone;
	const zones = Intl.supportedValuesOf('timeZone');

	let form = $derived({
		...settings,
		repeat: String(settings.repeat_minutes),
		escalate: String(settings.escalate_channel ?? ''),
		// Nobody chose a zone yet: take the reader's.
		quiet_zone: settings.quiet ? settings.quiet_zone : HERE
	});

	function save(event) {
		event.preventDefault();
		const { repeat, escalate, ...rest } = form;
		run(() => call('set_alert_settings', { ...rest, repeat_minutes: Number(repeat), escalate_channel: escalate ? Number(escalate) : null }), 'Delivery settings saved.');
	}
</script>

<Card title="Delivery" icon="clock">
	<form class="space-y-4" onsubmit={save}>
		<div class="grid gap-3 md:grid-cols-2">
			<Select label="Repeat until somebody acknowledges" options={REPEAT} bind:value={form.repeat} />
			<Select label="After 1 hour without an answer, also send to" options={[['', 'Nobody else'], ...channels.map((c) => [String(c.id), c.name])]} bind:value={form.escalate} />
		</div>
		<Checkbox label="Put alerts of one host into one message" bind:checked={form.group_by_host} />
		<Checkbox label="Quiet hours" hint="Messages wait and are sent afterwards." bind:checked={form.quiet} />
		{#if form.quiet}
			<div class="enter grid gap-3 sm:grid-cols-3">
				<Field label="From" type="time" required bind:value={form.quiet_from} />
				<Field label="Until" type="time" required bind:value={form.quiet_to} />
				<Select label="Time zone" options={zones.includes(form.quiet_zone) ? zones : [form.quiet_zone, ...zones]} bind:value={form.quiet_zone} />
			</div>
			<Checkbox label="Critical alerts still come through" bind:checked={form.critical_always} />
		{/if}
		<Button variant="primary" type="submit" icon="save">Save</Button>
	</form>
</Card>
