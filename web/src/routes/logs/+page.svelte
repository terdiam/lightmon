<script>
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { call } from '#lib/session.svelte.js';
	import Badge from '#lib/ui/Badge.svelte';
	import Button from '#lib/ui/Button.svelte';
	import Chart from '#lib/ui/Chart.svelte';
	import Checkbox from '#lib/ui/Checkbox.svelte';
	import Field from '#lib/ui/Field.svelte';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import Segmented from '#lib/ui/Segmented.svelte';
	import Select from '#lib/ui/Select.svelte';

	const RANGES = ['1h', '24h', '7d', '30d'];
	const LEVELS = [['7', 'Everything'], ['6', 'Without debug'], ['4', 'Warnings and errors'], ['3', 'Errors only']];
	const badge = (level) =>
		level <= 3 ? { status: 'crit', label: level < 3 ? 'Critical' : 'Error' } : level === 4 ? { status: 'warn', label: 'Warning' } : { status: 'off', label: level === 7 ? 'Debug' : 'Info' };

	let hosts = $state([]);
	let host = $state(page.url.searchParams.get('host') ?? '');
	let source = $state(page.url.searchParams.get('source') ?? '');
	let level = $state(page.url.searchParams.get('level') ?? '6');
	let range = $state('1h');
	let text = $state('');
	/** What was searched for: `text` after a pause in typing. */
	let query = $state('');
	let live = $state(true);

	let lines = $state(null);
	let next = $state(null);
	let counts = $state([]);
	let step = $state(60);
	let error = $state('');
	let busy = $state(false);

	const search = (before) => ({
		host_id: host ? Number(host) : null,
		source: source.trim() || null,
		level: Number(level),
		text: query,
		range,
		before
	});
	const explain = (e) => (e.status === 408 ? 'That took too long. Choose one host or a shorter time.' : e.message);

	let latest = 0;
	async function load() {
		const mine = ++latest;
		try {
			const answer = await call('logs', search(null));
			if (mine !== latest) return; // a slower, older answer
			({ lines, next, counts, step } = answer);
			error = '';
		} catch (e) {
			if (mine === latest) error = explain(e);
		}
	}
	async function older() {
		busy = true;
		live = false;
		try {
			const mine = latest;
			const answer = await call('logs', search(next));
			if (mine === latest) {
				lines.push(...answer.lines);
				next = answer.next;
			}
		} catch (e) {
			error = explain(e);
		}
		busy = false;
	}

	onMount(() => call('hosts').then((h) => (hosts = h), () => {}));
	$effect(() => {
		const typed = text;
		const timer = setTimeout(() => (query = typed), 300);
		return () => clearTimeout(timer);
	});
	$effect(() => {
		search(null); // what a change of filters depends on
		load();
	});
	$effect(() => {
		if (!live) return;
		const timer = setInterval(load, 10_000);
		return () => clearInterval(timer);
	});

	// The server leaves out times without lines; here they are zeros.
	const HOURS = { '1h': 1, '24h': 24, '7d': 168, '30d': 720 };
	let filled = $derived.by(() => {
		const known = new Map(counts.map((c) => [c[0], c]));
		const last = Math.floor(Date.now() / 1000 / step) * step;
		const slots = Math.ceil((HOURS[range] * 3600) / step);
		return Array.from({ length: slots }, (_, i) => last - (slots - 1 - i) * step).map((at) => known.get(at) ?? [at, 0, 0, 0]);
	});
	let series = $derived(['Errors', 'Warnings', 'Other'].map((label, i) => ({ label, points: filled.map((c) => [c[0], c[i + 1]]) })));
	const time = (us) => new Date(us / 1000).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit' });
</script>

<PageHeader title="Logs" subtitle="Passwords, tokens and keys are blanked on the host, before lines are sent" problem={error}>
	<Segmented label="Time range" options={RANGES} bind:value={range} />
</PageHeader>

<search class="card grid items-end gap-3 sm:grid-cols-2 lg:grid-cols-[2fr_1fr_1fr_1fr_auto]">
	<Field label="Search" icon="search" type="search" maxlength="200" placeholder="Part of a line" bind:value={text} />
	<Select label="Host" options={[['', 'All hosts'], ...hosts.map((h) => [String(h.id), h.name])]} bind:value={host} />
	<Field label="Source" type="search" maxlength="200" placeholder="All sources" bind:value={source} />
	<Select label="Importance" options={LEVELS} bind:value={level} />
	<Checkbox label="Live" bind:checked={live} />
</search>

{#if lines}
	<Chart title="Lines" subtitle="Matching lines over time" {step} format={(v) => (v == null ? '–' : v.toFixed(0))} colors={['var(--danger)', 'var(--warn)', 'var(--series-1)']} lines={series} />
	<section class="card p-0" aria-label="Log lines">
		{#if lines.length}
			<ol class="divide-y divide-line">
				{#each lines as line (line.seq)}
					<li class="grid items-start gap-x-4 gap-y-1 px-4 py-2 text-sm [contain-intrinsic-size:auto_2.5rem] [content-visibility:auto] lg:grid-cols-[9.5rem_6rem_minmax(8rem,14rem)_minmax(0,1fr)]">
						<time class="text-muted tabular-nums" datetime={new Date(line.us / 1000).toISOString()}>{time(line.us)}</time>
						<Badge {...badge(line.level)} />
						<span class="min-w-0 truncate">
							{#if !host}<a class="font-medium hover:underline" href="/host/{line.host_id}">{line.host}</a>{/if}
							<button class="cursor-pointer text-muted hover:text-ink hover:underline" type="button" title="Only {line.source}" onclick={() => (source = line.source)}>{line.source}</button>
						</span>
						<code class="min-w-0 text-xs leading-5 break-words whitespace-pre-wrap">{line.message}</code>
					</li>
				{/each}
			</ol>
			{#if next}<div class="border-t border-line p-3 text-center"><Button {busy} onclick={older}>Show older lines</Button></div>{/if}
		{:else}
			<p class="p-4 text-muted">No line matches. Try a longer time or fewer filters.</p>
		{/if}
	</section>
{:else if !error}
	<p class="text-muted" role="status">Loading…</p>
{/if}
