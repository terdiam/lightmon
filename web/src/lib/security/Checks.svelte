<script>
	// The security settings of one host, and what fail2ban does there.
	import Badge from '../ui/Badge.svelte';
	import { CHECK, CHECKS, fail2ban } from './severity.js';

	/** `host`: one of `hosts` in the answer of `security_overview`. */
	let { host } = $props();

	let guard = $derived(fail2ban(host));
</script>

{#if host.security}
	<ul class="divide-y divide-line border-y border-line text-sm">
		{#each host.checks as c (c.id)}
			<li class="flex flex-wrap items-start justify-between gap-x-4 gap-y-1 py-2.5">
				<div class="min-w-0 flex-1 basis-60">
					<span class="font-medium">{CHECKS[c.id] ?? c.id}</span>
					<span class="block text-muted">{c.detail}</span>
				</div>
				<Badge status={c.status} label={CHECK[c.status]} />
			</li>
		{/each}
		<li class="flex flex-wrap items-start justify-between gap-x-4 gap-y-1 py-2.5">
			<div class="min-w-0 flex-1 basis-60">
				<span class="font-medium">fail2ban</span>
				{#if !host.fail2ban}
					<span class="block text-muted">It blocks addresses that keep guessing passwords. Less needed where SSH only accepts keys.</span>
				{/if}
				{#each host.fail2ban?.jails ?? [] as jail (jail.name)}
					<span class="block wrap-anywhere text-muted">{jail.name}: {jail.banned} banned now, {jail.banned_total} in total{jail.addresses.length ? ` (${jail.addresses.join(', ')})` : ''}</span>
				{/each}
			</div>
			<Badge {...guard} />
		</li>
	</ul>
{:else}
	<p class="text-sm text-muted">The agent on this host does not report this yet. Update it with the install command.</p>
{/if}
