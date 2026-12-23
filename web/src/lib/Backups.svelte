<script>
	// Admin settings for encrypted backups, and the backups made so far.
	import { onMount } from 'svelte';
	import { bytes, uptime, when } from '#lib/format.js';
	import { call } from '#lib/session.svelte.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Button from '#lib/ui/Button.svelte';
	import Checkbox from '#lib/ui/Checkbox.svelte';
	import Field from '#lib/ui/Field.svelte';
	import Icon from '#lib/ui/Icon.svelte';
	import Select from '#lib/ui/Select.svelte';
	import SettingsSection from '#lib/ui/SettingsSection.svelte';
	import Table from '#lib/ui/Table.svelte';

	const HERE = Intl.DateTimeFormat().resolvedOptions().timeZone;
	const zones = Intl.supportedValuesOf('timeZone');
	const NO_S3 = { endpoint: '', region: 'us-east-1', bucket: '', prefix: 'lightmon', access_key: '' };
	const STATES = { ok: ['ok', 'Done'], running: ['warn', 'Running'], failed: ['crit', 'Failed'] };
	const place = (b) => [b.local && 'This server', b.remote && 'S3'].filter(Boolean).join(' and ') || '–';
	const COLUMNS = [
		{ label: 'Made', value: (b) => b.started },
		{ label: 'Size', value: (b) => b.bytes },
		{ label: 'Stored in', value: place, filter: true },
		{ label: 'Result', value: (b) => STATES[b.status][1], filter: true }
	];

	let form = $state(null);
	let list = $state([]);
	/** The private key, only right after it was made. */
	let key = $state('');
	let saved = $state(false);
	let status = $state('');
	let problem = $state('');
	let running = $derived(list.some((b) => b.status === 'running'));

	async function load() {
		const data = await call('backups');
		list = data.list;
		return data.settings;
	}
	async function reset() {
		const s = await load();
		form = { ...s, zone: s.recipient ? s.zone : HERE, remote: Boolean(s.s3), s3: { ...NO_S3, ...s.s3 }, secret: '' };
	}
	onMount(() => {
		reset().catch((e) => (problem = e.message));
		// Keeps the list current while a backup runs.
		const timer = setInterval(() => running && load().catch(() => {}), 2000);
		return () => clearInterval(timer);
	});

	async function run(work, done) {
		status = problem = '';
		try {
			await work();
			status = done;
		} catch (e) {
			problem = e.status === 422 ? 'Check the times, the storage address and its keys.' : e.message;
		}
	}

	const newKey = () =>
		(!form.recipient || confirm('Make a new backup key? Backups made so far still need the old one.')) &&
		run(async () => {
			key = (await call('backup_key')).key;
			saved = false;
			form.recipient = 'new';
		}, '');

	const save = (event) => {
		event.preventDefault();
		run(async () => {
			const { enabled, at, zone, keep_days, keep_weeks, local, remote, s3, secret } = form;
			await call('set_backups', { enabled, at, zone, keep_days, keep_weeks, local, s3: remote ? s3 : null, s3_secret: secret || null });
			await reset();
		}, 'Backups saved.');
	};

	const now = () =>
		run(async () => {
			await call('run_backup');
			// The entry appears a moment after the answer.
			await new Promise((r) => setTimeout(r, 500));
			await load();
		}, 'Backup started.');
</script>

<SettingsSection title="Automatic backups" icon="backup" hint="The whole database, encrypted before it is stored. This server cannot read its own backups." {status} {problem}>
	{#if form}
		<div class="space-y-6">
			{#if key}
				<div class="enter space-y-3 rounded-md border border-line bg-surface p-4">
					<p class="flex items-center gap-2 font-medium text-warn"><Icon name="warning" size={16} />Save this key now. It is not shown again.</p>
					<p class="max-w-prose text-sm text-muted">Without it no backup can be restored. Keep it away from this server, together with a copy of the server key file.</p>
					<pre class="max-h-32 overflow-auto text-xs break-all whitespace-pre-wrap">{key}</pre>
					<div class="flex flex-wrap items-center gap-x-6 gap-y-2">
						<a class="btn" href="data:text/plain;charset=utf-8,{encodeURIComponent(`${key}\n`)}" download="lightmon-backup-key.txt"><Icon name="download" size={16} />Download key</a>
						<Checkbox label="I have saved the key" bind:checked={saved} />
						<Button disabled={!saved} onclick={() => (key = '')}>Hide key</Button>
					</div>
				</div>
			{/if}
			{#if !form.recipient}
				<p class="text-sm text-muted">Backups are off. They need a key first.</p>
				<Button variant="primary" icon="key" onclick={newKey}>Create backup key</Button>
			{:else}
				<form class="space-y-4" onsubmit={save}>
					<Checkbox label="Back up every day" bind:checked={form.enabled} />
					<div class="grid items-start gap-4 @xl:grid-cols-2 @5xl:grid-cols-4">
						<Field label="Time" icon="clock" type="time" required bind:value={form.at} />
						<Select label="Time zone" options={zones.includes(form.zone) ? zones : [form.zone, ...zones]} bind:value={form.zone} />
						<Field label="Daily copies to keep" type="number" min="1" max="365" required bind:value={form.keep_days} />
						<Field label="Weekly copies to keep" type="number" min="0" max="520" required bind:value={form.keep_weeks} />
					</div>
					<div class="flex flex-wrap gap-x-8">
						<Checkbox label="Keep on this server" bind:checked={form.local} />
						<Checkbox label="Send to S3 storage" bind:checked={form.remote} />
					</div>
					{#if form.local && !form.remote}<p class="flex items-center gap-2 text-sm text-warn"><Icon name="warning" size={16} />If this server is lost, so are its backups.</p>{/if}
					{#if form.remote}
						<div class="enter grid items-start gap-4 @xl:grid-cols-2 @5xl:grid-cols-3">
							<Field label="Address" type="url" placeholder="https://s3.eu-central-1.amazonaws.com" required bind:value={form.s3.endpoint} />
							<Field label="Region" required bind:value={form.s3.region} />
							<Field label="Bucket" required bind:value={form.s3.bucket} />
							<Field label="Folder (optional)" bind:value={form.s3.prefix} />
							<Field label="Access key" autocomplete="off" required bind:value={form.s3.access_key} />
							<Field label="Secret key" type="password" autocomplete="new-password" required={!form.has_s3_secret} placeholder={form.has_s3_secret ? 'Saved. Type to replace.' : ''} bind:value={form.secret} />
						</div>
					{/if}
					<div class="flex flex-wrap gap-3">
						<Button variant="primary" type="submit" icon="save" disabled={!form.local && !form.remote}>Save backups</Button>
						<Button icon="backup" disabled={running} onclick={now}>{running ? 'Backing up…' : 'Back up now'}</Button>
						<Button icon="key" onclick={newKey}>New key</Button>
					</div>
				</form>
				<Table label="Backups" columns={COLUMNS} rows={list} empty="No backup yet.">
					{#snippet row(b)}
						<td class="cell tabular-nums">{when(b.started)}{#if b.finished}<span class="block text-xs text-muted">took {b.finished - b.started < 60 ? `${b.finished - b.started} s` : uptime(b.finished - b.started)}</span>{/if}</td>
						<td class="cell tabular-nums">{b.bytes ? bytes(b.bytes) : '–'}</td>
						<td class="cell">{place(b)}{#if b.file}<span class="block max-w-64 truncate text-xs text-muted" title={b.file}>{b.file}</span>{/if}</td>
						<td class="cell"><Badge status={STATES[b.status][0]} label={STATES[b.status][1]} />{#if b.error}<p class="min-w-60 max-w-96 text-xs break-words whitespace-normal text-muted">{b.error}</p>{/if}</td>
					{/snippet}
				</Table>
			{/if}
		</div>
	{/if}
</SettingsSection>
