<script>
	// One server: a single line on wide screens, a small card on narrow ones.
	import Badge from './Badge.svelte';
	import GroupTag from './GroupTag.svelte';
	import Icon from './Icon.svelte';
	import Meter from './Meter.svelte';
	import { rate, uptime } from '../format.js';
	import { STATUS, hostStatus } from './status.js';

	/** `history`: statuses of the past hour, oldest first. `menu`: content of the row's ⋯ menu. `group`: its host group. */
	let { host, href = undefined, onopen = undefined, history = undefined, menu = undefined, group = undefined } = $props();

	const id = $props.id();
	const WORST = ['ok', 'warn', 'crit', 'off'];
	const OVERLAY = 'after:absolute after:inset-0 focus-visible:outline-none focus-visible:after:outline-2 focus-visible:after:-outline-offset-2 focus-visible:after:outline-accent';
	let status = $derived(hostStatus(host));
	// An offline host has no current values: show a dash, not a zero.
	let cpu = $derived(host.online ? host.cpu : null);
	let memory = $derived(host.online && host.memory_total ? (host.memory_used / host.memory_total) * 100 : null);
	let disk = $derived(host.online && host.disk_total ? (host.disk_used / host.disk_total) * 100 : null);
	// Two minutes per bar so they stay visible in a narrow column; the worse one wins.
	let bars = $derived(
		history?.reduce((out, s, i) => {
			if (i % 2 === 0) out.push(s);
			else if (WORST.indexOf(s) > WORST.indexOf(out.at(-1))) out[out.length - 1] = s;
			return out;
		}, [])
	);
</script>

<li class="host-row relative grid gap-y-2 bg-surface py-2.5 pr-4 pl-3 text-sm transition-colors hover:bg-line/30 {history ? 'with-history' : ''} {menu ? 'with-menu' : ''}">
	<span class="absolute inset-y-0 left-0 w-1 {STATUS[status].bar}" aria-hidden="true"></span>
	<div class="min-w-0 pl-1">
		<!-- The name is the real link; its ::after stretches it over the whole row. -->
		{#if onopen}
			<button class="block max-w-full cursor-pointer truncate font-semibold {OVERLAY}" type="button" onclick={onopen}>{host.name}</button>
		{:else}
			<a class="block truncate font-semibold {OVERLAY}" {href}>{host.name}</a>
		{/if}
		<div class="flex gap-2 text-xs text-muted">
			{#if group}<GroupTag {group} class="shrink-0 max-w-3/5!" />{/if}
			<span class="min-w-0 truncate" title={host.os}>{host.os}</span>
		</div>
	</div>
	<div class="status"><Badge {status} /></div>
	<div class="meter"><Meter compact label="CPU" value={cpu} /></div>
	<div class="meter"><Meter compact label="Memory" value={memory} /></div>
	<div class="meter"><Meter compact label="Disk" value={disk} hint={host.disk_mount === '/' ? '' : host.disk_mount} /></div>
	<div class="fact tabular-nums"><span class="label mr-1">Load</span>{host.online && host.load != null ? host.load.toFixed(2) : '–'}</div>
	<div class="fact text-xs tabular-nums">
		{#if host.online}
			<span class="flex items-center gap-1"><Icon name="download" size={12} class="text-muted" /><span class="sr-only">Received </span>{rate(host.net_rx)}</span>
			<span class="flex items-center gap-1"><Icon name="upload" size={12} class="text-muted" /><span class="sr-only">Sent </span>{rate(host.net_tx)}</span>
		{:else}–{/if}
	</div>
	<div class="fact tabular-nums"><span class="label mr-1">Up</span>{host.online && host.uptime != null ? uptime(host.uptime) : '–'}</div>
	{#if bars}
		<div class="history flex h-4 items-end gap-px" role="img" aria-label="Status over the last hour: {history.filter((s) => s !== 'ok').length} of {history.length} minutes had a problem">
			{#each bars as slot}
				<span class="flex-1 rounded-[1px] {STATUS[slot].bar} {slot === 'ok' ? 'h-2 opacity-60' : 'h-4'}"></span>
			{/each}
		</div>
	{/if}
	{#if menu}
		<!-- Above the row's click area. -->
		<div class="more relative z-10">
			<button class="grid size-8 cursor-pointer place-content-center rounded-md text-muted hover:bg-line hover:text-ink pointer-coarse:size-11" type="button" popovertarget="{id}-menu" aria-label="Actions for {host.name}" style:anchor-name="--{id}">
				<Icon name="more" size={18} />
			</button>
			<div id="{id}-menu" popover class="pop row-menu card w-60 space-y-3 text-ink shadow-xl" style:position-anchor="--{id}">{@render menu()}</div>
		</div>
	{/if}
</li>

<style>
	@supports (position-area: bottom) {
		.row-menu {
			inset: auto;
			margin: 4px 0;
			position-area: bottom span-left;
			position-try-fallbacks: flip-block;
		}
	}
</style>
