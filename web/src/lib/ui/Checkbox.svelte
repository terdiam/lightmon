<script>
	let { label, checked = $bindable(false), hint = '', class: className = '', ...rest } = $props();
</script>

<label class="flex min-h-9 cursor-pointer items-center gap-3 text-sm {className}">
	<input type="checkbox" bind:checked {...rest} />
	<span>{label}{#if hint}<span class="block text-muted">{hint}</span>{/if}</span>
</label>
