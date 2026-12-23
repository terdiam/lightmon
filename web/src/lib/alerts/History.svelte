<script>
	// Past alerts, and for admins every message that was sent or not.
	import { uptime, when } from '#lib/format.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Card from '#lib/ui/Card.svelte';
	import Table from '#lib/ui/Table.svelte';
	import { STATUS } from '#lib/ui/status.js';

	/** `notifications` is null for those who may not see channels. */
	let { past, notifications } = $props();

	const EVENTS = { firing: 'Alert', repeat: 'Reminder', escalated: 'Escalation', resolved: 'Resolved' };
	const RESULTS = { sent: ['ok', 'Delivered'], queued: ['warn', 'Waiting'], failed: ['crit', 'Failed'] };
	const title = (r) => `${r.title}${Object.keys(r.labels).length ? ` (${Object.values(r.labels).join(', ')})` : ''}`;
	const PAST = [
		{ label: 'Ended', value: (r) => r.resolved },
		{ label: 'Host', value: (r) => r.host ?? 'lightmon', filter: true },
		{ label: 'Alert', value: title },
		{ label: 'Severity', value: (r) => STATUS[r.severity].label, filter: true },
		{ label: 'Lasted', value: (r) => r.resolved - r.started }
	];
	const SENT = [
		{ label: 'Time', value: (r) => r.time },
		{ label: 'Host', value: (r) => r.host ?? 'lightmon', filter: true },
		{ label: 'Message', value: (r) => `${EVENTS[r.event]}: ${title(r)}` },
		{ label: 'Channel', value: (r) => r.channel, filter: true },
		{ label: 'Result', value: (r) => RESULTS[r.status][1], filter: true }
	];
</script>

<Card title="Past alerts" icon="clock">
	<Table label="Past alerts" columns={PAST} rows={past} empty="No alert has ended yet.">
		{#snippet row(r)}
			<td class="cell tabular-nums">{when(r.resolved)}</td>
			<td class="cell font-medium">{r.host ?? 'lightmon'}</td>
			<td class="cell">{title(r)}</td>
			<td class="cell"><Badge status={r.severity} /></td>
			<td class="cell tabular-nums">{uptime(r.resolved - r.started)}</td>
		{/snippet}
	</Table>
</Card>
{#if notifications}
	<Card title="Messages" icon="logs">
		<Table label="Messages" columns={SENT} rows={notifications} empty="No messages yet.">
			{#snippet row(r)}
				<td class="cell tabular-nums">{when(r.time)}</td>
				<td class="cell font-medium">{r.host ?? 'lightmon'}</td>
				<td class="cell">{EVENTS[r.event]}: {title(r)}</td>
				<td class="cell">{r.channel}</td>
				<td class="cell">
					<Badge status={RESULTS[r.status][0]} label={RESULTS[r.status][1]} />
					{#if r.error}<p class="max-w-80 truncate text-xs text-muted" title={r.error}>{r.error}, tried {r.attempts}×</p>{/if}
				</td>
			{/snippet}
		</Table>
	</Card>
{/if}
