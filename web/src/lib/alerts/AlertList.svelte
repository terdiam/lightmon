<script>
	// Open alerts with acknowledge and silence.
	import { call, session } from '#lib/session.svelte.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Button from '#lib/ui/Button.svelte';
	import { when } from '#lib/format.js';
	import { current } from './metrics.js';
	import { refreshAlerts } from './store.svelte.js';

	/** `host`: leave out the host name, on the page of that host. `limit`: the rest is behind a button. */
	let { list, host = false, limit = Infinity } = $props();

	let all = $state(false);
	let visible = $derived(all ? list : list.slice(0, limit));

	let problem = $state('');
	let may = $derived(session.user.role !== 'viewer');

	async function run(op, params) {
		problem = '';
		try {
			await call(op, params);
			await refreshAlerts();
		} catch (e) {
			problem = e.message;
		}
	}
	const silence = ({ host_id, rule_id }) => {
		const now = Math.floor(Date.now() / 1000);
		run('create_silence', { host_id, group_id: null, rule_id, starts: now, ends: now + 3600, repeat: 'none', reason: 'Silenced for 1 hour' });
	};
	const labels = (alert) => Object.values(alert.labels).join(', ');
</script>

<p class="text-danger" role="alert">{problem}</p>
<ul class="enter-list space-y-2">
	{#each visible as alert (alert.id)}
		<li class="card flex flex-wrap items-center gap-x-4 gap-y-2 {alert.acked || alert.silenced ? 'opacity-75' : ''}">
			<Badge status={alert.severity} />
			<div class="min-w-0 flex-1 basis-64">
				<p class="font-medium break-words">
					{#if !host}{#if alert.host_id}<a class="hover:underline" href="/host/{alert.host_id}">{alert.host}</a>{:else}lightmon{/if}:{/if}
					{alert.title}{labels(alert) ? ` (${labels(alert)})` : ''}
				</p>
				<p class="text-sm text-muted">
					{#if current(alert)}Now {current(alert)}.{/if}
					Since {when(alert.started)}.
					{alert.detail}
				</p>
			</div>
			{#if alert.acked}
				<span class="text-sm text-muted">Acknowledged by {alert.acked_by}</span>
			{:else if alert.silenced}
				<span class="text-sm text-muted">Silenced</span>
			{:else if may}
				<div class="flex flex-wrap gap-2">
					<Button icon="check" onclick={() => run('ack_alert', { id: alert.id })}>Acknowledge</Button>
					{#if alert.host_id}<Button icon="bell" onclick={() => silence(alert)}>Silence 1 h</Button>{/if}
				</div>
			{/if}
		</li>
	{/each}
</ul>
{#if list.length > limit}
	<Button aria-expanded={all} onclick={() => (all = !all)}>{all ? 'Show fewer' : `Show all ${list.length} alerts`}</Button>
{/if}
