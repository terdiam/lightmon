<script>
	// What could be used to break in: known vulnerabilities, settings, guessed passwords.
	import { page } from '$app/state';
	import { when } from '#lib/format.js';
	import Bans from '#lib/security/Bans.svelte';
	import Hosts from '#lib/security/Hosts.svelte';
	import Vulnerabilities from '#lib/security/Vulnerabilities.svelte';
	import { open, release } from '#lib/security/severity.js';
	import { call, isAdmin } from '#lib/session.svelte.js';
	import Button from '#lib/ui/Button.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import Segmented from '#lib/ui/Segmented.svelte';
	import Stat from '#lib/ui/Stat.svelte';

	const TABS = [['vulnerabilities', 'Vulnerabilities'], ['hosts', 'Hosts'], ['fail2ban', 'fail2ban']];
	const linked = page.url.hash.slice(1);
	let tab = $state(TABS.some(([key]) => key === linked) ? linked : 'vulnerabilities');
	let data = $state(null);
	let status = $state('');
	let problem = $state('');

	async function load() {
		try {
			data = await call('security_overview');
			problem = '';
		} catch (e) {
			problem = e.message;
		}
	}
	$effect(() => {
		load();
		const timer = setInterval(load, 30_000);
		return () => clearInterval(timer);
	});

	async function refresh() {
		status = problem = '';
		try {
			await call('refresh_vulnerabilities');
			status = 'New data is on its way. A large distribution takes a few minutes.';
		} catch (e) {
			problem = e.message;
		}
	}

	let hosts = $derived(data?.hosts ?? []);
	let feeds = $derived(data?.feeds ?? []);
	let failed = $derived(feeds.filter((f) => f.error));
	// As old as the oldest part of it.
	let age = $derived(feeds.length && feeds.every((f) => f.fetched) ? Math.min(...feeds.map((f) => f.fetched)) : null);
	const sum = (key) => hosts.reduce((n, h) => n + (h[key] ?? 0), 0);
	const having = (key) => hosts.filter((h) => h[key]).length;
	const on = (n) => `on ${n} ${n === 1 ? 'host' : 'hosts'}`;
	let improve = $derived(hosts.filter((h) => open(h.checks).length));
	let banned = $derived(hosts.reduce((n, h) => n + (h.fail2ban?.jails ?? []).reduce((m, j) => m + j.banned, 0), 0));
	let stopped = $derived(hosts.filter((h) => h.fail2ban && !h.fail2ban.running).length);
	// Changes when a host was compared again.
	let compared = $derived(Math.max(0, ...hosts.map((h) => h.scanned ?? 0)));
	let ready = $derived(hosts.some((h) => h.scanned && !h.problem));
</script>

<PageHeader
	title="Security"
	subtitle={!data ? undefined : data.source === 'off' ? 'Looking for vulnerabilities is switched off' : age ? `Vulnerability data of ${when(age)}` : failed.length ? 'Vulnerability data is incomplete' : 'Getting vulnerability data'}
	{status}
	{problem}
>
	{#if isAdmin() && data && data.source !== 'off'}<Button icon="download" onclick={refresh}>Get new data</Button>{/if}
	<Segmented label="Section" options={TABS} bind:value={tab} />
</PageHeader>

{#if data}
	<div class="grid grid-cols-2 gap-3 lg:grid-cols-4">
		<Stat label="Used in attacks" value={ready ? sum('exploited') : '–'} detail={ready ? on(having('exploited')) : 'Not compared yet'} icon="critical" status={!ready ? 'off' : sum('exploited') ? 'crit' : 'ok'} />
		<Stat label="Critical, update available" value={ready ? sum('critical') : '–'} detail={ready ? `${on(having('critical'))}, and ${sum('high')} high` : 'Not compared yet'} icon="shield" status={!ready ? 'off' : sum('critical') ? 'crit' : sum('high') ? 'warn' : 'ok'} />
		<Stat label="Hosts with settings to improve" value={improve.length} detail="of {hosts.filter((h) => h.security).length} that report them" icon="settings" status={improve.length ? 'warn' : 'ok'} />
		<Stat label="Addresses banned now" value={banned} detail={stopped ? `fail2ban does not run ${on(stopped)}` : `fail2ban runs ${on(hosts.filter((h) => h.fail2ban?.running).length)}`} icon="lock" status={stopped ? 'crit' : undefined} />
	</div>

	{#if failed.length}
		<div class="card text-sm">
			<p>Some vulnerability data could not be renewed. Older data stays in use; hosts without any are not compared. The next attempt is within an hour.</p>
			<ul class="mt-1 text-muted">
				{#each failed as f (f.release)}<li>{f.release === 'kev' ? 'Used in attacks (CISA)' : release(f.release)}: {f.error}{f.fetched ? `, using data of ${when(f.fetched)}` : ''}</li>{/each}
			</ul>
		</div>
	{/if}

	{#key tab}
		<div class="enter">
			{#if tab === 'vulnerabilities'}
				{#if data.source === 'off'}
					<p class="card">Looking for vulnerabilities is switched off. {#if isAdmin()}<a class="text-accent underline" href="/settings">Choose where the data comes from</a> to use it.{/if}</p>
				{:else if !ready}
					<p class="card text-muted">No host was compared yet. This needs a current agent, and the first download of vulnerability data takes a few minutes.</p>
				{:else}
					<Vulnerabilities refresh={compared} />
				{/if}
			{:else if tab === 'hosts'}
				<Hosts {hosts} />
			{:else}
				<Bans {hosts} />
			{/if}
		</div>
	{/key}
{:else if !problem}
	<p class="text-muted" role="status">Loading…</p>
{/if}
