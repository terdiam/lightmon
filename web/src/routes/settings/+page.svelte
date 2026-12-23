<script>
	import { onMount } from 'svelte';
	import Backups from '#lib/Backups.svelte';
	import Source from '#lib/security/Source.svelte';
	import SecuritySettings from '#lib/SecuritySettings.svelte';
	import { call, isAdmin, session } from '#lib/session.svelte.js';
	import Checkbox from '#lib/ui/Checkbox.svelte';
	import Button from '#lib/ui/Button.svelte';
	import Field from '#lib/ui/Field.svelte';
	import Icon from '#lib/ui/Icon.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import SettingsSection from '#lib/ui/SettingsSection.svelte';

	let loadError = $state('');
	/** Outcome of the last action, shown in the section it belongs to. */
	let result = $state({});
	let retention = $state(null);
	let old = $state('');
	let next = $state('');
	let mfaRoles = $state([]);
	// Single sign-on accounts have no local password to change.
	let hasPassword = $state(true);

	async function load() {
		hasPassword = (await call('security')).has_password;
		if (isAdmin()) [retention, mfaRoles] = await Promise.all([call('retention'), call('mfa_policy')]);
	}
	onMount(() => load().catch((e) => (loadError = e.message)));

	const outcome = (at) => (result.at === at ? { status: result.status, problem: result.problem } : {});

	async function run(event, at, work, done) {
		event.preventDefault();
		result = {};
		try {
			await work();
			await load();
			result = { at, status: done };
		} catch (e) {
			result = { at, problem: e.message };
		}
	}

	async function changePassword(event) {
		event.preventDefault();
		try {
			await call('change_password', { old, new: next });
			session.user = null;
		} catch (e) {
			result = { at: 'password', problem: e.status === 403 ? 'The current password is wrong.' : e.message };
		}
	}
</script>

<PageHeader title="Settings" subtitle="Your account{isAdmin() ? ', data and backups' : ''}" problem={loadError} />

<div class="@container divide-y divide-line border-y border-line">
	<SecuritySettings />

	{#if hasPassword}
		<SettingsSection title="Change password" icon="key" hint="Changing it signs you out everywhere." {...outcome('password')}>
			<form class="space-y-4" onsubmit={changePassword}>
				<input type="text" autocomplete="username" value={session.user.username} hidden readonly />
				<div class="grid items-start gap-4 @3xl:grid-cols-2">
					<Field label="Old password" icon="key" type="password" autocomplete="current-password" required bind:value={old} />
					<Field label="New password" icon="key" type="password" autocomplete="new-password" minlength="12" hint="At least 12 characters." required bind:value={next} />
				</div>
				<Button variant="primary" type="submit" icon="save">Change and sign out</Button>
			</form>
		</SettingsSection>
	{/if}

	{#if isAdmin()}
		<SettingsSection title="Require a second factor" icon="shield" hint="These roles must set one up before they can do anything else. Single sign-on users follow the provider's rules." {...outcome('policy')}>
			<form class="space-y-4" onsubmit={(e) => run(e, 'policy', () => call('set_mfa_policy', { roles: mfaRoles }), 'Requirement saved.')}>
				<div class="flex flex-wrap gap-x-8">
					{#each [['admin', 'Admins'], ['operator', 'Operators'], ['viewer', 'Viewers']] as [role, label]}
						<Checkbox {label} checked={mfaRoles.includes(role)} onchange={(e) => (mfaRoles = e.currentTarget.checked ? [...mfaRoles, role] : mfaRoles.filter((r) => r !== role))} />
					{/each}
				</div>
				<Button type="submit" icon="save">Save requirement</Button>
			</form>
		</SettingsSection>

		{#if retention}
			<SettingsSection title="Data retention" icon="backup" hint="How long each level of detail is kept." {...outcome('retention')}>
				<form class="space-y-4" onsubmit={(e) => run(e, 'retention', () => call('set_retention', retention), 'Retention saved.')}>
					<div class="grid gap-4 @xl:grid-cols-2 @5xl:grid-cols-4">
						{#each [['raw_days', 'Raw samples', 3], ['m1_days', '1 minute rollup', 4], ['h1_days', '1 hour rollup', 4], ['logs_days', 'Logs', 1]] as [key, label, min]}
							<Field {label} type="number" {min} max="3650" hint="days" required bind:value={retention[key]} />
						{/each}
					</div>
					<p class="flex items-center gap-2 text-sm text-warn"><Icon name="warning" size={16} />Shortening a period deletes older data for good.</p>
					<Button type="submit" icon="save">Save retention</Button>
				</form>
			</SettingsSection>
		{/if}
		<Source />
		<Backups />
	{/if}
</div>
