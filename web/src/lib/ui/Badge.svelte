<script>
	import Icon from './Icon.svelte';
	import { STATUS } from './status.js';

	let { status, label = undefined } = $props();
</script>

<span class="inline-flex items-center align-middle gap-1.5 text-sm font-medium whitespace-nowrap {STATUS[status].text}">
	<Icon name={STATUS[status].icon} size={16} />
	{label ?? STATUS[status].label}
</span>
