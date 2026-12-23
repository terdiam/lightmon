<script>
	import { onMount } from 'svelte';
	import { getPasskey, passkeyError, passkeysSupported } from './passkey.js';
	import { call, session } from './session.svelte.js';
	import Button from './ui/Button.svelte';
	import Field from './ui/Field.svelte';
	import Icon from './ui/Icon.svelte';

	const SSO_ERRORS = {
		denied: 'Your account is not allowed to use lightmon.',
		conflict: 'A local account already has your username. Ask an admin to rename or remove it.',
		failed: 'Single sign-on did not work. Try again.'
	};

	let username = $state('');
	let password = $state('');
	let code = $state('');
	/** The second step: `{ ticket, totp, passkey }`. */
	let mfa = $state(null);
	let methods = $state({ passkeys: false, sso: null });
	let busy = $state(false);
	let error = $state('');

	onMount(async () => {
		const reason = new URLSearchParams(location.search).get('sso');
		if (reason) {
			error = SSO_ERRORS[reason] ?? SSO_ERRORS.failed;
			history.replaceState(null, '', location.pathname);
		}
		try {
			methods = await (await fetch('/api/auth/methods')).json();
		} catch {
			// The password form still works.
		}
	});

	async function attempt(work, refused) {
		busy = true;
		error = '';
		try {
			await work();
		} catch (e) {
			error = e.status === 401 ? refused : passkeyError(e);
		}
		busy = false;
	}
	const enter = async () => (session.user = await call('me'));

	function signIn(event) {
		event.preventDefault();
		attempt(async () => {
			const reply = await call('login', { username, password });
			password = '';
			if (reply.mfa) mfa = reply.mfa;
			else await enter();
		}, 'Wrong username or password, or the account is locked for 15 minutes.');
	}

	function sendCode(event) {
		event.preventDefault();
		attempt(async () => {
			await call('mfa_code', { ticket: mfa.ticket, code });
			await enter();
		}, 'That code did not work. After five tries the account locks for 15 minutes.');
	}

	const passkeyAsSecond = () =>
		attempt(async () => {
			const { ticket, options } = await call('mfa_passkey_start', { ticket: mfa.ticket });
			await call('mfa_passkey_finish', { ticket, credential: await getPasskey(options) });
			await enter();
		}, 'That passkey was refused. Sign in again.');

	const passkeyOnly = () =>
		attempt(async () => {
			const { ticket, options } = await call('passkey_login_start');
			const credential = await getPasskey(options);
			try {
				await call('passkey_login_finish', { ticket, credential });
			} catch (e) {
				if (e.status !== 404) throw e;
				// Lets the password manager stop offering a passkey that was deleted here.
				await PublicKeyCredential.signalUnknownCredential?.({ rpId: options.publicKey.rpId, credentialId: credential.id });
				throw new Error('That passkey is no longer registered. Sign in another way.');
			}
			await enter();
		}, 'That passkey was refused.');

	function back() {
		mfa = null;
		code = error = '';
	}
</script>

<main class="enter mx-auto mt-16 max-w-sm p-4">
	<div class="card flex flex-col gap-3">
		<h1 class="flex items-center gap-2 text-xl font-semibold"><Icon name="logo" size={28} class="text-accent" /> {mfa ? 'One more step' : 'Sign in to lightmon'}</h1>

		{#if mfa}
			{#if mfa.passkey && passkeysSupported()}
				<Button variant="primary" icon="passkey" {busy} onclick={passkeyAsSecond}>Use your passkey</Button>
			{/if}
			{#if mfa.totp}
				<form class="flex flex-col gap-3" onsubmit={sendCode}>
					<Field label="Code from your authenticator app" icon="shield" name="one-time-code" autocomplete="one-time-code" autocapitalize="none" spellcheck="false" hint="Or one of your recovery codes." required bind:value={code} />
					<Button variant="primary" type="submit" {busy}>Verify</Button>
				</form>
			{/if}
			<p class="text-sm text-danger" role="alert">{error}</p>
			<Button onclick={back}>Back</Button>
		{:else}
			<form class="flex flex-col gap-3" method="post" onsubmit={signIn}>
				<Field label="Username" icon="user" name="username" autocomplete="username" autocapitalize="none" autocorrect="off" spellcheck="false" required bind:value={username} />
				<Field label="Password" icon="key" type="password" name="password" autocomplete="current-password" required bind:value={password} />
				<p class="text-sm text-danger" role="alert">{error}</p>
				<Button variant="primary" type="submit" {busy}>{busy ? 'Signing in…' : 'Sign in'}</Button>
			</form>
			{#if methods.passkeys && passkeysSupported()}
				<Button icon="passkey" onclick={passkeyOnly}>Sign in with a passkey</Button>
			{/if}
			{#if methods.sso}
				<a class="btn inline-flex items-center justify-center gap-2" href="/api/auth/oidc/start" data-sveltekit-reload><Icon name="key" size={16} />Sign in with {methods.sso}</a>
			{/if}
		{/if}
	</div>
</main>
