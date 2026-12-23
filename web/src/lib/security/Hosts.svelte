<script>
	// One line per host: what to update, which settings to improve.
	import { when } from '../format.js';
	import Badge from '../ui/Badge.svelte';
	import SidePanel from '../ui/SidePanel.svelte';
	import Table from '../ui/Table.svelte';
	import Checks from './Checks.svelte';
	import { fail2ban, open, system } from './severity.js';

	let { hosts } = $props();

	let selected = $state(null);
	// Counts of a host that was not compared mean nothing.
	const known = (h) => h.scanned && !h.problem;
	const count = (key) => (h) => (known(h) ? h[key] : -1);
	const columns = [
		{ label: 'Host', value: (h) => h.name },
		{ label: 'System', value: system, filter: true },
		{ label: 'Used in attacks', value: count('exploited') },
		{ label: 'Critical', value: count('critical') },
		{ label: 'High', value: count('high') },
		{ label: 'Other', value: count('other') },
		{ label: 'Settings', value: (h) => (h.security ? open(h.checks).length : -1) },
		{ label: 'fail2ban', value: (h) => fail2ban(h)?.label ?? '–', filter: true },
		{ label: 'Compared', value: (h) => h.scanned ?? 0 }
	];
</script>

{#snippet amount(h, key, status)}
	{#if !known(h)}<span class="text-muted">–</span>{:else if h[key]}<Badge {status} label={h[key]} />{:else}0{/if}
{/snippet}

<Table label="Security of the hosts" {columns} rows={hosts} empty={hosts.length ? undefined : 'No hosts yet.'}>
	{#snippet row(h)}
		<td class="cell"><button class="cursor-pointer font-medium text-accent hover:underline pointer-coarse:min-h-11" type="button" onclick={() => (selected = h)}>{h.name}</button></td>
		<td class="cell">{system(h)}</td>
		<td class="cell tabular-nums">{@render amount(h, 'exploited', 'crit')}</td>
		<td class="cell tabular-nums">{@render amount(h, 'critical', 'crit')}</td>
		<td class="cell tabular-nums">{@render amount(h, 'high', 'warn')}</td>
		<td class="cell tabular-nums">{known(h) ? h.other : '–'}</td>
		<td class="cell">
			{#if !h.security}<span class="text-muted">–</span>
			{:else if open(h.checks).length}<Badge status={open(h.checks).some((c) => c.status === 'crit') ? 'crit' : 'warn'} label="{open(h.checks).length} to improve" />
			{:else}<Badge status="ok" label="Good" />{/if}
		</td>
		<td class="cell">{#if fail2ban(h)}<Badge {...fail2ban(h)} />{:else}<span class="text-muted">–</span>{/if}</td>
		<td class="cell text-muted">{h.problem || (h.scanned ? when(h.scanned) : 'Not yet')}</td>
	{/snippet}
</Table>

{#if selected}
	<SidePanel title={selected.name} onclose={() => (selected = null)}>
		<Checks host={selected} />
		{#if selected.images?.length}
			<div>
				<h2 class="text-sm font-semibold">Container images</h2>
				<ul class="mt-1 divide-y divide-line border-y border-line text-sm">
					{#each selected.images as i (i.image)}
						<li class="py-2">
							<span class="font-medium wrap-anywhere">{i.image}</span>
							<span class="block text-muted">{i.problem ? `Not compared: ${i.problem}` : `${system(i)}, ${i.packages} packages`}</span>
						</li>
					{/each}
				</ul>
			</div>
		{/if}
		<a class="btn" href="/host/{selected.id}#security">Open host</a>
	</SidePanel>
{/if}
