<script>
	import '../app.css';
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import Login from '#lib/Login.svelte';
	import SecuritySettings from '#lib/SecuritySettings.svelte';
	import Button from '#lib/ui/Button.svelte';
	import Shell from '#lib/ui/Shell.svelte';
	import { refreshAlerts, waiting } from '#lib/alerts/store.svelte.js';
	import { call, isAdmin, session } from '#lib/session.svelte.js';

	let { children } = $props();
	let error = $state('');

	onMount(async () => {
		try {
			session.user = await call('me');
		} catch (e) {
			if (e.status !== 401) error = e.message;
		}
		session.ready = true;
	});

	// Keeps the menu badge and every list of alerts up to date.
	let signedIn = $derived(!!session.user && !session.user.must_enroll);
	$effect(() => {
		if (!signedIn) return;
		refreshAlerts();
		const timer = setInterval(refreshAlerts, 15_000);
		return () => clearInterval(timer);
	});

	// Under Settings in the menu.
	const SETTINGS = [
		{ href: '/settings/groups', label: 'Host groups', icon: 'cluster' },
		{ href: '/settings/tokens', label: 'Tokens', icon: 'key' }
	];
	let path = $derived(page.url.pathname);
	// A page below a menu entry, such as one group, belongs to it.
	let current = $derived(SETTINGS.find((s) => path.startsWith(s.href))?.href ?? path);

	let items = $derived(
		[
			{ href: '/', label: 'Hosts', icon: 'server', group: 'Monitor' },
			{ href: '/alerts', label: 'Alerts', icon: 'bell', group: 'Monitor', badge: waiting().length },
			{ href: '/checks', label: 'Checks', icon: 'globe', group: 'Monitor' },
			{ href: '/anomalies', label: 'Anomalies', icon: 'anomaly', group: 'Monitor' },
			{ href: '/security', label: 'Security', icon: 'shield', group: 'Monitor' },
			{ href: '/logs', label: 'Logs', icon: 'logs', group: 'Monitor' },
			isAdmin() && { href: '/users', label: 'Users', icon: 'users', group: 'Manage' },
			isAdmin() && { href: '/audit', label: 'Audit log', icon: 'audit', group: 'Manage' },
			{ href: '/settings', label: 'Settings', icon: 'settings', group: 'Manage', children: isAdmin() ? SETTINGS.map((s) => ({ ...s, id: s.href })) : [] }
		]
			.filter(Boolean)
			.map((item) => ({ ...item, id: item.href }))
	);

	async function savePhoto(avatar) {
		session.user = await call('set_avatar', { avatar });
	}

	async function signOut() {
		await call('logout').catch(() => {});
		session.user = null;
	}
</script>

{#if error}
	<p class="p-6 text-danger" role="alert">{error}</p>
{:else if !session.ready}
	<p class="p-6 text-muted">Loading…</p>
{:else if !session.user}
	<Login />
{:else if session.user.must_enroll}
	<main class="space-y-4 p-3 md:p-5">
		<h1 class="text-xl font-semibold">Set up a second factor</h1>
		<p class="text-muted">Your role requires one. Add an authenticator app or a passkey to continue.</p>
		<div class="@container divide-y divide-line border-y border-line">
			<SecuritySettings onchange={async () => (session.user = await call('me'))} />
		</div>
		<Button onclick={signOut}>Sign out</Button>
	</main>
{:else}
	<Shell {items} {current} user={session.user} account={{ settingsHref: '/settings', onsignout: signOut, onphoto: savePhoto }}>
		{@render children()}
	</Shell>
{/if}
