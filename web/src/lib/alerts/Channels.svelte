<script>
	import { call } from '#lib/session.svelte.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Button from '#lib/ui/Button.svelte';
	import Icon from '#lib/ui/Icon.svelte';
	import Checkbox from '#lib/ui/Checkbox.svelte';
	import Field from '#lib/ui/Field.svelte';
	import Select from '#lib/ui/Select.svelte';
	import SidePanel from '#lib/ui/SidePanel.svelte';
	import Table from '#lib/ui/Table.svelte';

	/** Both do the work and reload the page's data; `commit` throws, `run` reports. */
	let { channels, run, commit } = $props();

	/** `secret` fields are stored encrypted and never come back. */
	const KINDS = {
		telegram: {
			label: 'Telegram', icon: 'bell', settings: { chat_id: '', api_url: '' },
			fields: [
				{ key: 'token', secret: true, label: 'Bot token', type: 'password', hint: 'From @BotFather.' },
				{ key: 'chat_id', label: 'Chat ID', placeholder: '-1001234567890', required: true }
			]
		},
		email: {
			label: 'Email', icon: 'logs', settings: { server: '', port: 587, security: 'starttls', username: '', from: '', to: '' },
			fields: [
				{ key: 'server', label: 'Mail server', placeholder: 'smtp.example.com', required: true },
				{ key: 'port', label: 'Port', type: 'number', min: 1, max: 65535, required: true },
				{ key: 'security', label: 'Encryption', options: [['starttls', 'STARTTLS (587)'], ['tls', 'TLS (465)'], ['none', 'None, own network only']] },
				{ key: 'username', label: 'Username (optional)' },
				{ key: 'token', secret: true, label: 'Password', type: 'password', optional: true },
				{ key: 'from', label: 'From', type: 'email', required: true },
				{ key: 'to', label: 'To', hint: 'Several with commas.', required: true }
			]
		},
		slack: { label: 'Slack', icon: 'network', settings: {}, fields: [{ key: 'url', secret: true, label: 'Incoming webhook URL', type: 'url', placeholder: 'https://hooks.slack.com/services/…' }] },
		discord: { label: 'Discord', icon: 'users', settings: {}, fields: [{ key: 'url', secret: true, label: 'Webhook URL', type: 'url', placeholder: 'https://discord.com/api/webhooks/…' }] },
		webhook: {
			label: 'Webhook', icon: 'service', settings: {},
			fields: [
				{ key: 'url', secret: true, label: 'URL', type: 'url', placeholder: 'https://hooks.example.com/lightmon' },
				{ key: 'token', secret: true, label: 'Signing key (optional)', type: 'password', optional: true, hint: 'Sent as an HMAC in X-Lightmon-Signature.' }
			]
		}
	};

	const blank = (kind) => ({ id: null, kind, name: '', enabled: true, settings: { ...KINDS[kind].settings }, secret: { token: '', url: '' } });
	const load = (channel) => ({ ...channel, settings: { ...KINDS[channel.kind].settings, ...channel.settings }, secret: { token: '', url: '' } });

	const COLUMNS = [
		{ label: 'Channel', value: (c) => c.name },
		{ label: 'Status', value: (c) => (c.enabled ? 'On' : 'Off'), filter: true },
		{ label: 'Kind', value: (c) => KINDS[c.kind].label, filter: true },
		{ label: 'Actions' }
	];

	/** The channel in the panel; without `id` it is a new one. */
	let form = $state(null);
	let tested = $state({});

	function save() {
		const { id, kind, name, enabled, settings, secret } = form;
		const typed = Object.values(secret).some(Boolean);
		return commit(
			() =>
				call('save_channel', {
					id, enabled,
					name: name.trim() || KINDS[kind].label,
					settings: { kind, ...settings },
					secret: typed || !id ? secret : null
				}).catch((e) => {
					if (e.status === 422 && id && !typed) throw new Error('Not saved. If the server changed, type its password or token again.');
					if (e.status === 422) throw new Error('Not saved. Check the addresses and the token.');
					if (e.status === 409) throw new Error('Another channel already has this name.');
					throw e;
				}),
			'Channel saved.'
		);
	}

	async function test(id) {
		tested[id] = { busy: true };
		try {
			const { error } = await call('test_channel', { id });
			tested[id] = error ? { problem: `Not sent: ${error}.` } : { done: 'Test message sent.' };
		} catch (e) {
			tested[id] = { problem: e.message };
		}
	}
	const remove = ({ id, name }) => confirm(`Delete the channel "${name}"?`) && run(() => call('delete_channel', { id }), 'Channel deleted.');
</script>

{#snippet fields()}
	{#each KINDS[form.kind].fields as { key, secret, options, optional, required, ...field } (key)}
		{#if options}
			<Select label={field.label} {options} bind:value={form.settings[key]} />
		{:else if secret}
			<Field {...field} autocomplete={field.type === 'password' ? 'new-password' : 'off'} required={!form.id && !optional} placeholder={form.id ? 'Saved. Type to replace.' : field.placeholder} bind:value={form.secret[key]} />
		{:else}
			<Field {...field} autocomplete="off" {required} bind:value={form.settings[key]} />
		{/if}
	{/each}
{/snippet}

<Table label="Channels" columns={COLUMNS} rows={channels} empty={channels.length ? undefined : 'No channel yet, so alerts are only shown here.'}>
	{#snippet actions()}<Button variant="primary" icon="plus" onclick={() => (form = blank('telegram'))}>Add channel</Button>{/snippet}
	{#snippet row(channel)}
		{const result = $derived(tested[channel.id])}
		<td class="cell w-full min-w-48 whitespace-normal">
			<span class="font-medium wrap-anywhere">{channel.name}</span>
			<p class="text-xs text-good" role="status">{result?.busy ? 'Sending…' : (result?.done ?? '')}</p>
			<p class="text-xs wrap-anywhere text-danger" role="alert">{result?.problem ?? ''}</p>
		</td>
		<td class="cell"><Badge status={channel.enabled ? 'ok' : 'off'} label={channel.enabled ? 'On' : 'Off'} /></td>
		<td class="cell"><span class="flex items-center gap-2"><Icon name={KINDS[channel.kind].icon} size={16} class="text-muted" />{KINDS[channel.kind].label}</span></td>
		<td class="cell">
			<div class="flex justify-end gap-2">
				<Button icon="bell" disabled={result?.busy} aria-label="Send a test to {channel.name}" onclick={() => test(channel.id)}>Send test</Button>
				<Button icon="edit" aria-label="Edit channel {channel.name}" onclick={() => (form = load(channel))}>Edit</Button>
				<Button variant="danger" icon="trash" aria-label="Delete channel {channel.name}" onclick={() => remove(channel)} />
			</div>
		</td>
	{/snippet}
</Table>
<p class="text-sm text-muted">Tokens, passwords and webhook addresses are stored encrypted and are never shown again.</p>

{#if form}
	<SidePanel title={form.id ? 'Edit channel' : 'Add channel'} submit={form.id ? 'Save channel' : 'Add channel'} icon={form.id ? 'save' : 'plus'} onsubmit={save} onclose={() => (form = null)}>
		{#if form.id}
			<Checkbox label="Send alerts here" bind:checked={form.enabled} />
		{:else}
			<Select label="Kind" options={Object.entries(KINDS).map(([key, k]) => [key, k.label])} bind:value={() => form.kind, (kind) => (form = blank(kind))} />
		{/if}
		<Field label={form.id ? 'Name' : 'Name (optional)'} maxlength="64" required={Boolean(form.id)} placeholder={KINDS[form.kind].label} bind:value={form.name} />
		{@render fields()}
	</SidePanel>
{/if}
