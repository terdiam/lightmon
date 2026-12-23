<script>
	// What differs from the usual for a host at this time of the week.
	import { METRICS } from '#lib/alerts/metrics.js';
	import { bytes, number, when } from '#lib/format.js';
	import { call, isAdmin, session } from '#lib/session.svelte.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Button from '#lib/ui/Button.svelte';
	import Card from '#lib/ui/Card.svelte';
	import Chart from '#lib/ui/Chart.svelte';
	import Icon from '#lib/ui/Icon.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import RadioGroup from '#lib/ui/RadioGroup.svelte';
	import Segmented from '#lib/ui/Segmented.svelte';
	import Stat from '#lib/ui/Stat.svelte';

	const KINDS = { metric: ['cpu', 'Metric'], log: ['logs', 'Logs'], security: ['shield', 'Security'], forecast: ['clock', 'Forecast'] };
	const SENSITIVITY = [
		{ value: 'low', label: 'Low', hint: 'Only large jumps.', icon: 'check' },
		{ value: 'normal', label: 'Normal', hint: 'Recommended.', icon: 'gauge' },
		{ value: 'high', label: 'High', hint: 'Small changes too.', icon: 'warning' }
	];
	let answer = $state(null);
	let settings = $state(null);
	let kind = $state('all');
	let past = $state('open');
	let selected = $state(null);
	let history = $state(null);
	let status = $state('');
	let problem = $state('');

	async function load() {
		try {
			answer = await call('anomalies');
			problem = '';
		} catch (e) {
			problem = e.message;
		}
	}
	$effect(() => {
		load();
		if (isAdmin()) call('anomaly_settings').then((s) => (settings = s), (e) => (problem = e.message));
		const timer = setInterval(load, 30_000);
		return () => clearInterval(timer);
	});

	let list = $derived(answer?.list ?? []);
	let open = $derived(list.filter((a) => !a.ended));
	let shown = $derived(list.filter((a) => !a.ended === (past === 'open') && (kind === 'all' || a.kind === kind)));
	let current = $derived(shown.find((a) => a.id === selected) ?? shown[0]);
	let critical = $derived(open.filter((a) => a.severity === 'crit').length);
	let forecast = $derived(open.filter((a) => a.kind === 'forecast'));

	const format = (metric) => (metric?.includes('bytes') ? (v) => bytes(v) + (metric.endsWith('second') ? '/s' : '') : (METRICS[metric]?.format ?? number));
	const same = (a, b) => Object.keys(a).length === Object.keys(b).length && Object.entries(a).every(([k, v]) => b[k] === v);

	// The chart of the one that is open, not reloaded with every refresh of the list.
	let shownId = $derived(current?.id);
	$effect(() => {
		history = null;
		if (!shownId || !current?.metric) return;
		const { id, host_id, metric, labels, kind } = current;
		call('metrics', { host_id, names: [metric], range: kind === 'forecast' ? '7d' : '24h' }).then(
			(h) => id === shownId && (history = { step: h.step, points: h.series.find((s) => same(s.labels, labels))?.points ?? [] }),
			(e) => (problem = e.message)
		);
	});

	async function run(work, done) {
		status = problem = '';
		try {
			await work();
			status = done;
			await load();
		} catch (e) {
			problem = e.message;
		}
	}
	const dismiss = (a) => run(() => call('dismiss_anomaly', { id: a.id }), a.metric ? 'Noted. Values like this count as normal for four weeks.' : 'Noted. This port is known from now on.');
	const save = () => run(() => call('set_anomaly_settings', settings), 'Sensitivity saved.');
</script>

<PageHeader title="Anomalies" subtitle="What differs from the usual for a host at this time of the week" {status} {problem}>
	{#if isAdmin()}<a class="btn" href="/alerts#delivery"><Icon name="bell" size={16} />Alerts {settings?.alerts ? 'on' : 'off'}</a>{/if}
	<Segmented label="Time" options={[['open', 'Now'], ['past', 'Last 7 days']]} bind:value={past} />
	<Segmented label="Kind" options={[['all', 'All'], ['metric', 'Metrics'], ['log', 'Logs'], ['security', 'Security'], ['forecast', 'Forecast']]} bind:value={kind} />
</PageHeader>

{#if answer}
	<div class="grid grid-cols-2 gap-3 lg:grid-cols-4">
		<Stat label="Open anomalies" value={open.length} detail="{critical} critical" icon="anomaly" status={critical ? 'crit' : open.length ? 'warn' : 'ok'} />
		<Stat label="Hosts affected" value={new Set(open.map((a) => a.host_id)).size} icon="server" status={open.length ? 'warn' : 'ok'} />
		<Stat label="Disks filling up" value={forecast.length} detail={forecast[0] ? `${forecast[0].host}, ${forecast[0].labels.mount}` : 'None within 14 days'} icon="disk" status={forecast.length ? 'warn' : 'ok'} />
		<Stat label="History of the oldest host" value="{Math.floor(answer.days ?? 0)} days" detail="The comparison with past weeks starts after 14 days" icon="clock" status={answer.days >= 14 ? 'ok' : 'off'} />
	</div>

	{#if current}
		<div class="grid items-start gap-4 xl:grid-cols-[24rem_minmax(0,1fr)]">
			<ul class="enter-list max-h-[40rem] divide-y divide-line overflow-y-auto rounded-xl border border-line bg-surface" aria-label="Detected anomalies">
				{#each shown as a (a.id)}
					<li>
						<button class="flex w-full cursor-pointer items-start gap-3 p-3 text-left transition-colors hover:bg-line/40 {current.id === a.id ? 'bg-accent/10' : ''}" type="button" aria-pressed={current.id === a.id} onclick={() => (selected = a.id)}>
							<span class="grid size-9 shrink-0 place-content-center rounded-lg {a.severity === 'crit' ? 'bg-danger/15 text-danger' : 'bg-warn/15 text-warn'}"><Icon name={KINDS[a.kind][0]} size={18} /></span>
							<span class="min-w-0 flex-1">
								<span class="block text-sm font-semibold">{a.title}</span>
								<span class="block text-xs text-muted">{a.host}, since {when(a.started)}</span>
								<span class="mt-0.5 flex items-center gap-1 text-xs {a.alerted ? 'text-accent' : 'text-muted'}"><Icon name="bell" size={12} />{a.alerted ? 'Alert raised' : 'No alert'}</span>
							</span>
							<Badge status={a.severity} />
						</button>
					</li>
				{/each}
			</ul>

			{#key current.id}
				<div class="enter min-w-0 space-y-4">
					<Card title="{current.host}: {current.title}" icon={KINDS[current.kind][0]}>
						{#if current.value != null}
							<dl class="grid gap-3 sm:grid-cols-3">
								<div><dt class="text-xs text-muted">Observed</dt><dd class="text-lg font-semibold text-danger">{format(current.metric)(current.value)}</dd></div>
								<div><dt class="text-xs text-muted">{current.kind === 'forecast' ? 'Room in total' : 'Usually'}</dt><dd class="text-lg font-semibold">{format(current.metric)(current.expected)}</dd></div>
								<div><dt class="text-xs text-muted">How unusual (5 is reported, 10 is the most)</dt><dd class="text-lg font-semibold tabular-nums">{current.score}</dd></div>
							</dl>
						{/if}
						<p class="mt-3 flex gap-2 text-sm"><Icon name="info" size={16} class="mt-0.5 shrink-0 text-muted" />{current.detail}</p>
						{#if current.ended}
							<p class="mt-2 text-sm text-muted">Over since {when(current.ended)}{current.dismissed_by ? `, called expected by ${current.dismissed_by}` : ''}.</p>
						{/if}
						<div class="mt-3 flex flex-wrap gap-2">
							{#if !current.ended && session.user.role !== 'viewer'}<Button icon="check" onclick={() => dismiss(current)}>This is expected</Button>{/if}
							<a class="btn" href="/host/{current.host_id}"><Icon name="server" size={16} />Open host</a>
							<a class="btn" href="/logs?host={current.host_id}{current.kind === 'log' ? '&level=3' : ''}"><Icon name="logs" size={16} />Logs</a>
						</div>
					</Card>
					{#if history?.points.length}
						<Chart
							title={METRICS[current.metric]?.name ?? current.title}
							subtitle={Object.values(current.labels).join(' ') || current.host}
							step={history.step}
							format={format(current.metric)}
							lines={[
								{ label: 'Actual', points: history.points },
								...(current.expected == null ? [] : [{ label: current.kind === 'forecast' ? 'Total' : 'Usually', points: history.points.map((p) => [p[0], current.expected]) }])
							]}
						/>
					{/if}
				</div>
			{/key}
		</div>
	{:else}
		<p class="card text-muted">{past === 'open' ? 'Nothing unusual right now.' : 'Nothing of this kind ended in the last 7 days.'}</p>
	{/if}

	{#if settings}
		<Card title="Detection" icon="settings">
			<RadioGroup legend="Sensitivity" options={SENSITIVITY} bind:value={() => settings.sensitivity, (v) => ((settings.sensitivity = v), save())} />
		</Card>
	{/if}
{:else if !problem}
	<p class="text-muted" role="status">Loading…</p>
{/if}
