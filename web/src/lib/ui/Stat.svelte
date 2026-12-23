<script>
	import Icon from './Icon.svelte';
	import Sparkline from './Sparkline.svelte';
	import { STATUS } from './status.js';

	let { label, value, detail = '', icon, status = undefined, trend = undefined } = $props();

	const TILE = { ok: 'bg-good/15 text-good', warn: 'bg-warn/15 text-warn', crit: 'bg-danger/15 text-danger', off: 'bg-line text-muted' };
</script>

<div class="card flex flex-col gap-2">
	<div class="flex items-start gap-3">
		<span class="grid size-10 shrink-0 place-content-center rounded-lg {status ? TILE[status] : 'bg-accent/15 text-accent'}">
			<Icon name={icon} size={22} />
		</span>
		<dl class="min-w-0">
			<dt class="text-sm text-muted">{label}</dt>
			<dd class="text-2xl leading-tight font-semibold tabular-nums">{value}</dd>
		</dl>
	</div>
	{#if trend}<Sparkline values={trend} class={status ? STATUS[status].text : 'text-accent'} />{/if}
	{#if detail}<p class="mt-auto text-xs text-muted">{detail}</p>{/if}
</div>
