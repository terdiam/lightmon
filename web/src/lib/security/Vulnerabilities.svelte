<script>
	// Known vulnerabilities of all hosts, or of one.
	import { when } from '../format.js';
	import { call } from '../session.svelte.js';
	import Badge from '../ui/Badge.svelte';
	import Icon from '../ui/Icon.svelte';
	import Segmented from '../ui/Segmented.svelte';
	import SidePanel from '../ui/SidePanel.svelte';
	import Table from '../ui/Table.svelte';
	import { release, SEVERITY, version } from './severity.js';

	/** `refresh`: load again when this changes. */
	let { hostId = null, refresh = undefined } = $props();

	let which = $state('fixable');
	let answer = $state(null);
	let problem = $state('');
	let selected = $state(null);
	let places = $state(null);

	$effect(() => {
		refresh;
		const [host_id, all] = [hostId, which === 'all'];
		call('vulnerabilities', { host_id, all }).then(
			(a) => {
				if (host_id !== hostId || all !== (which === 'all')) return; // a slower, older answer
				answer = { ...a, list: a.list.map((v) => ({ ...v, key: v.id, id: `${v.release} ${v.id} ${v.package}` })) };
				problem = '';
			},
			(e) => (problem = e.message)
		);
	});

	async function open(v) {
		selected = v;
		places = null;
		try {
			const found = await call('vulnerability', { release: v.release, id: v.key, package: v.package });
			places = hostId ? found.filter((p) => p.host_id === hostId) : found;
		} catch (e) {
			problem = e.message;
			selected = null;
		}
	}

	const name = (v) => v.cves?.[0] ?? v.key;
	let columns = $derived([
		{ label: 'Severity', value: (v) => SEVERITY[v.severity].label, order: (v) => v.severity, filter: true },
		// All of them, so that the search finds each.
		{ label: 'Vulnerability', value: (v) => [...(v.cves ?? []), v.key].join(' ') },
		{ label: 'Used in attacks', value: (v) => (v.exploited ? 'Yes' : 'No'), filter: true },
		{ label: 'Package', value: (v) => v.package },
		{ label: 'Installed', value: (v) => version(v.installed) },
		{ label: 'Fixed in', value: (v) => version(v.fixed) },
		{ label: 'System', value: (v) => release(v.release), filter: true },
		...(hostId ? [] : [{ label: 'Hosts', value: (v) => v.hosts }]),
		{ label: 'In images', value: (v) => v.images },
		{ label: 'Found', value: (v) => v.first_seen }
	]);
</script>

<p class="text-sm text-danger" role="alert">{problem}</p>
{#if answer}
	{#if answer.total > answer.list.length}
		<p class="mb-3 text-sm text-muted">These are the {answer.list.length} most serious of {answer.total}.</p>
	{/if}
	<Table label="Vulnerabilities" {columns} rows={answer.list} empty={answer.total ? undefined : which === 'all' ? 'No known vulnerabilities.' : 'Every known fix is installed.'}>
		{#snippet actions()}
			<Segmented label="Which vulnerabilities" options={[['fixable', 'Update available'], ['all', 'All']]} bind:value={which} />
		{/snippet}
		{#snippet row(v)}
			<td class="cell"><Badge {...SEVERITY[v.severity]} /></td>
			<td class="cell">
				<button class="cursor-pointer font-medium text-accent hover:underline pointer-coarse:min-h-11" type="button" onclick={() => open(v)}>{name(v)}</button>
				{#if v.cves?.length > 1}<span class="text-muted">and {v.cves.length - 1} more</span>{/if}
			</td>
			<td class="cell">{#if v.exploited}<Badge status="crit" label="Yes" />{:else}<span class="text-muted">No</span>{/if}</td>
			<td class="cell">{v.package}</td>
			<td class="cell tabular-nums">{version(v.installed)}</td>
			<td class="cell tabular-nums">{#if v.fixed}{version(v.fixed)}{:else}<span class="text-muted">No update yet</span>{/if}</td>
			<td class="cell">{release(v.release)}</td>
			{#if !hostId}<td class="cell tabular-nums">{v.hosts}</td>{/if}
			<td class="cell tabular-nums">{v.images}</td>
			<td class="cell text-muted">{when(v.first_seen)}</td>
		{/snippet}
	</Table>
	{#if which !== 'all' && answer.waiting}
		<p class="mt-3 text-sm text-muted">{answer.waiting} more have no update from the distribution yet. Those used in attacks are listed above in any case.</p>
	{/if}
{:else if !problem}
	<p class="text-muted" role="status">Loading…</p>
{/if}

{#if selected}
	<SidePanel title="{name(selected)} in {selected.package}" onclose={() => (selected = null)}>
		<div class="flex flex-wrap items-center gap-x-4 gap-y-2">
			<Badge {...SEVERITY[selected.severity]} />
			{#if selected.score}<span class="text-sm text-muted">CVSS {selected.score.toFixed(1)}</span>{/if}
			{#if selected.exploited}<Badge status="crit" label="Used in attacks" />{/if}
		</div>
		<p class="text-sm">{selected.summary || 'The distribution gives no description.'}</p>
		{#if selected.fixed}
			<p class="flex gap-2 text-sm"><Icon name="info" size={16} class="mt-0.5 shrink-0 text-muted" />Update {selected.package} to {version(selected.fixed)} or later, then restart what uses it.</p>
		{:else}
			<p class="flex gap-2 text-sm"><Icon name="info" size={16} class="mt-0.5 shrink-0 text-muted" />The distribution has not published an update yet.</p>
		{/if}
		{#if selected.cves?.length > 1}
			<div>
				<h2 class="text-sm font-semibold">Fixes together</h2>
				<p class="mt-1 text-sm text-muted">{selected.cves.join(', ')}</p>
			</div>
		{/if}
		<div>
			<h2 class="text-sm font-semibold">Where</h2>
			{#if places}
				<ul class="mt-1 divide-y divide-line border-y border-line text-sm">
					{#each places as p (`${p.host_id} ${p.image}`)}
						<li class="py-2">
							<a class="font-medium text-accent hover:underline" href="/host/{p.host_id}">{p.host}</a>
							<span class="block wrap-anywhere text-muted">{p.image ? `Container image ${p.image}` : 'The host itself'}, version {version(p.installed)}</span>
						</li>
					{/each}
				</ul>
			{:else}
				<p class="mt-1 text-sm text-muted" role="status">Loading…</p>
			{/if}
		</div>
		<a class="btn inline-flex items-center gap-2" href="https://osv.dev/vulnerability/{encodeURIComponent(selected.key)}" target="_blank" rel="noreferrer"><Icon name="globe" size={16} />Read more on osv.dev</a>
	</SidePanel>
{/if}
