<script>
	// nginx, Caddy, PHP-FPM, and addresses that should answer.
	import Badge from '#lib/ui/Badge.svelte';
	import Card from '#lib/ui/Card.svelte';
	import Chart from '#lib/ui/Chart.svelte';
	import Table from '#lib/ui/Table.svelte';

	/** `state` is the answer of `host_state`; `metrics` that of `metrics`. */
	let { state, metrics } = $props();

	let servers = $derived(state.web?.data ?? []);
	let checks = $derived(state.checks?.data ?? []);

	const SERVER = { ok: 'Running', warn: 'No figures', crit: 'Overloaded' };
	const CHECK = { ok: 'Answers', warn: 'Certificate ends soon', crit: 'Failing' };
	const CHECKS = [
		{ label: 'Address', value: (r) => r.name },
		{ label: 'State', value: (r) => CHECK[r.status], filter: true },
		{ label: 'Time', value: (r) => r.ms },
		{ label: 'Certificate', value: (r) => r.certificate_days },
		{ label: 'Answer', value: (r) => r.detail }
	];
	const days = (n) => (n == null ? '–' : n < 0 ? `ended ${Math.ceil(-n)} days ago` : `${Math.floor(n)} days left`);
	const ms = (v) => (v == null ? '–' : `${v.toFixed(v < 10 ? 1 : 0)} ms`);
	const each = (v) => (v == null ? '–' : `${+v.toFixed(2)}/s`);
	const count = (v) => (v == null ? '–' : `${+v.toFixed(1)}`);

	/** One line per server, pool or address. Answers: only the classes that occurred. */
	const all = (name) =>
		metrics.series
			.filter((s) => s.name === name && (name !== 'http_answers_per_second' || s.points.some((p) => p[1])))
			.slice(0, 8).map((s) => ({ label: Object.values(s.labels).join(' '), points: s.points }));
	const CHARTS = [
		['nginx_requests_per_second', 'nginx requests', 'Answered per second', each],
		['nginx_connections', 'nginx connections', 'Open right now', count],
		['caddy_requests_per_second', 'Caddy requests', 'Answered per second', each],
		['caddy_errors_per_second', 'Caddy errors', 'Answers with a 5xx code per second', each],
		['caddy_latency_ms', 'Caddy latency', 'Average time per request', ms],
		['php_fpm_requests_per_second', 'PHP requests', 'Accepted per second, by pool', each],
		['php_fpm_active', 'Busy PHP processes', 'By pool', count],
		['php_fpm_queue', 'PHP queue', 'Requests waiting for a free process', count],
		['http_answers_per_second', 'Answers by status', 'Per second, from the access logs', each],
		['check_ms', 'Response time', 'By address', ms]
	];
	let charts = $derived(CHARTS.map(([name, ...rest]) => [...rest, all(name)]).filter(([, , , lines]) => lines.length));
</script>

{#if checks.length}
	<Card title="Addresses" icon="check">
		<Table label="Addresses" columns={CHECKS} rows={checks}>
			{#snippet row(c)}
				<td class="cell max-w-80 truncate font-medium" title={c.name}>{c.name}</td>
				<td class="cell"><Badge status={c.status} label={CHECK[c.status]} /></td>
				<td class="cell tabular-nums">{ms(c.ms)}</td>
				<td class="cell tabular-nums">{days(c.certificate_days)}</td>
				<td class="cell max-w-96 truncate text-muted" title={c.detail}>{c.detail}</td>
			{/snippet}
		</Table>
	</Card>
{/if}
{#if servers.length}
	<Card title="Web servers and PHP" icon="server">
		<ul class="divide-y divide-line">
			{#each servers as server (server.kind + server.name)}
				<li class="flex flex-wrap items-center gap-x-4 gap-y-1 py-2.5 first:pt-0 last:pb-0">
					<span class="font-medium">{server.kind}</span>
					<span class="min-w-0 truncate text-sm text-muted" title={server.name}>{server.name}</span>
					<span class="ml-auto text-sm tabular-nums">{server.detail}</span>
					<Badge status={server.status} label={SERVER[server.status]} />
				</li>
			{/each}
		</ul>
	</Card>
{/if}
{#if charts.length}
	<div class="grid gap-4 lg:grid-cols-2">
		{#each charts as [title, subtitle, format, lines] (title)}
			<Chart {title} {subtitle} step={metrics.step} {format} {lines} />
		{/each}
	</div>
{/if}
{#if !checks.length && !servers.length}
	<p class="card text-muted">
		No web server found. nginx needs a <code>stub_status</code> page and PHP-FPM a <code>pm.status_path</code>. Addresses to
		check go into <code>/etc/lightmon/agent.toml</code> on the host.
	</p>
{/if}
