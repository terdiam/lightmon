<script>
	// How the signed-in account proves who it is: authenticator app and passkeys.
	import { onMount } from 'svelte';
	import { when } from './format.js';
	import { createPasskey, passkeyError, passkeysSupported } from './passkey.js';
	import { call } from './session.svelte.js';
	import Badge from './ui/Badge.svelte';
	import Button from './ui/Button.svelte';
	import Field from './ui/Field.svelte';
	import SettingsSection from './ui/SettingsSection.svelte';

	/** `onchange` runs after a factor is added, so a required-setup screen can move on. */
	let { onchange = undefined } = $props();

	let factors = $state(null);
	let password = $state('');
	let setup = $state(null);
	let code = $state('');
	let codes = $state(null);
	let name = $state('');
	/** Outcome of the last action, shown in the section it belongs to. */
	let result = $state({});
	let passkeysOn = $state(false);

	const load = async () => (factors = await call('security'));
	onMount(async () => {
		try {
			await load();
			passkeysOn = passkeysSupported() && (await (await fetch('/api/auth/methods')).json()).passkeys;
		} catch (e) {
			result = { problem: e.message };
		}
	});

	async function run(at, work, done = '') {
		result = {};
		try {
			await work();
			await load();
			result = { at, status: done };
		} catch (e) {
			result = { at, problem: e.status === 403 ? 'Wrong password or code. Five wrong tries lock the account for 15 minutes.' : passkeyError(e) };
		}
	}

	/** Changes that need the password; asks for it rather than failing. */
	function withPassword(at, work, done) {
		if (!password) return (result = { at, problem: 'Enter your current password above first.' });
		run(at, work, done);
	}

	const startTotp = () => withPassword('totp', async () => (setup = await call('totp_setup', { password })));
	const enableTotp = (event) => {
		event.preventDefault();
		run('totp', async () => {
			codes = (await call('totp_enable', { code: code.replace(/\s/g, '') })).recovery_codes;
			setup = null;
			code = '';
		}, 'Authenticator app is on.');
	};
	const disableTotp = () =>
		confirm('Turn off the authenticator app? Signing in will need only your password.') &&
		withPassword('totp', async () => {
			await call('totp_disable', { password });
			codes = null;
		}, 'Authenticator app is off.');
	const newCodes = () => withPassword('totp', async () => (codes = (await call('recovery_codes', { password })).recovery_codes), 'Old recovery codes no longer work.');
	const addPasskey = (event) => {
		event.preventDefault();
		withPassword('passkeys', async () => {
			const { ticket, options } = await call('passkey_register_start', { password });
			await call('passkey_register_finish', { ticket, name, credential: await createPasskey(options) });
			name = '';
		}, 'Passkey added.');
	};
	const removePasskey = (key) =>
		confirm(`Delete the passkey "${key.name}"?`) && withPassword('passkeys', () => call('passkey_delete', { password, id: key.id }), 'Passkey deleted.');

	const outcome = (at) => (result.at === at ? { status: result.status, problem: result.problem } : {});

	// A required-setup screen leaves only after the recovery codes were seen.
	const done = () => {
		codes = null;
		onchange?.();
	};
	$effect(() => {
		if (onchange && !codes && factors?.passkeys.length) onchange();
	});
</script>

{#if !factors}
	<SettingsSection title="Sign-in security" icon="shield" problem={result.problem}>
		{#if !result.problem}<p class="text-sm text-muted">Loading…</p>{/if}
	</SettingsSection>
{:else if !factors.has_password}
	<SettingsSection title="Sign-in security" icon="shield">
		<p class="text-sm text-muted">You sign in through single sign-on. Second factors are managed there.</p>
	</SettingsSection>
{:else}
	<SettingsSection title="Confirm it is you" icon="key" hint="Your password is needed to change the authenticator app or passkeys below.">
		<Field label="Current password" icon="key" type="password" autocomplete="current-password" bind:value={password} />
	</SettingsSection>

	<SettingsSection title="Authenticator app" icon="shield" hint="A code from your phone, asked after the password." {...outcome('totp')}>
		{#snippet badge()}<Badge status={factors.totp ? 'ok' : 'off'} label={factors.totp ? 'On' : 'Off'} />{/snippet}
		{#if codes}
			<div class="space-y-3">
				<p class="text-sm">Save these recovery codes now. Each works once, and they are not shown again.</p>
				<pre class="grid grid-cols-[repeat(auto-fit,minmax(12rem,1fr))] gap-x-6 gap-y-1 rounded-md border border-line bg-surface p-3 text-sm">{#each codes as c}<span>{c}</span>{/each}</pre>
				<div class="flex flex-wrap gap-2">
					<Button icon="save" onclick={() => navigator.clipboard.writeText(codes.join('\n')).then(() => (result = { at: 'totp', status: 'Copied.' }))}>Copy</Button>
					<Button variant="primary" icon="check" onclick={done}>I saved them</Button>
				</div>
			</div>
		{:else if factors.totp}
			<div class="flex flex-wrap items-center justify-between gap-3">
				<p class="text-sm">{factors.recovery_left} recovery codes left</p>
				<div class="flex flex-wrap gap-2">
					<Button onclick={newCodes}>New recovery codes</Button>
					<Button variant="danger" onclick={disableTotp}>Turn off</Button>
				</div>
			</div>
		{:else if setup}
			<div class="flex flex-wrap gap-6">
				<img class="shrink-0 self-start rounded-md bg-white p-2" width="200" height="200" alt="QR code for your authenticator app" src="data:image/svg+xml,{encodeURIComponent(setup.qr_svg)}" />
				<div class="min-w-0 flex-1 basis-64 space-y-3">
					<p class="text-sm">Scan with your authenticator app, then enter the 6-digit code it shows.</p>
					<p class="text-sm text-muted">Cannot scan? Type this key: <code class="break-all">{setup.secret}</code></p>
					<form class="flex flex-wrap items-end gap-3" onsubmit={enableTotp}>
						<Field label="6-digit code" name="one-time-code" autocomplete="one-time-code" inputmode="numeric" maxlength="7" class="flex-1" required bind:value={code} />
						<Button variant="primary" type="submit">Turn on</Button>
					</form>
				</div>
			</div>
		{:else}
			<Button variant="primary" icon="shield" onclick={startTotp}>Set up</Button>
		{/if}
	</SettingsSection>

	<SettingsSection title="Passkeys" icon="passkey" hint="Sign in with your fingerprint, face or security key, without a password." {...outcome('passkeys')}>
		<div class="space-y-4">
			<ul class="divide-y divide-line">
				{#each factors.passkeys as key (key.id)}
					<li class="flex items-center justify-between gap-3 py-2 first:pt-0">
						<div class="min-w-0">
							<p class="truncate text-sm font-medium">{key.name}</p>
							<p class="text-xs text-muted">Added {when(key.created)}{key.used ? `, last used ${when(key.used)}` : ''}</p>
						</div>
						<Button variant="danger" icon="trash" aria-label="Delete passkey {key.name}" onclick={() => removePasskey(key)} />
					</li>
				{:else}
					<li class="text-sm text-muted">No passkeys yet.</li>
				{/each}
			</ul>
			{#if passkeysOn}
				<form class="flex flex-wrap items-end gap-3" onsubmit={addPasskey}>
					<Field label="Name for the new passkey" icon="passkey" maxlength="64" placeholder="Laptop" class="flex-1" required bind:value={name} />
					<Button type="submit" icon="plus">Add passkey</Button>
				</form>
			{:else}
				<p class="text-sm text-muted">Passkeys need a supported browser and the server's public address (LIGHTMON_PUBLIC_URL).</p>
			{/if}
		</div>
	</SettingsSection>
{/if}
