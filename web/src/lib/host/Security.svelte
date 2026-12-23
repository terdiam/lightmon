<script>
	import { when } from '../format.js';
	import Checks from '../security/Checks.svelte';
	import Vulnerabilities from '../security/Vulnerabilities.svelte';
	import { call } from '../session.svelte.js';
	import Card from '../ui/Card.svelte';

	let { hostId } = $props();

	let host = $state(null);
	let source = $state('');
	let problem = $state('');
	$effect(() => {
		const id = hostId;
		call('security_overview').then(
			(o) => ((host = o.hosts.find((h) => h.id === id) ?? null), (source = o.source)),
			(e) => (problem = e.message)
		);
	});
</script>

<p class="text-sm text-danger" role="alert">{problem}</p>
{#if host}
	<Card title="Settings and fail2ban" icon="shield"><Checks {host} /></Card>
	<h2 class="text-lg font-semibold">Vulnerabilities</h2>
	{#if source === 'off'}
		<p class="card text-muted">Looking for vulnerabilities is switched off.</p>
	{:else if host.problem}
		<p class="card text-muted">{host.problem}</p>
	{:else if host.scanned}
		<p class="text-sm text-muted">{host.packages} packages, compared {when(host.scanned)}.</p>
		<Vulnerabilities {hostId} />
	{:else}
		<p class="card text-muted">This host was not compared yet.</p>
	{/if}
{:else if !problem}
	<p class="text-muted" role="status">Loading…</p>
{/if}
