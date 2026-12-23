<script>
	// The host table: column titles once, then one HostUnit per server.
	let { history = false, menu = false, children } = $props();
</script>

<div class="@container">
	<!-- Visual column titles; every value in a row carries its own label for screen readers. -->
	<div class="host-row hidden px-4 pb-1.5 text-xs font-medium text-muted @5xl:grid {history ? 'with-history' : ''} {menu ? 'with-menu' : ''}" aria-hidden="true">
		<span>Host</span><span>Status</span><span>CPU</span><span>Memory</span><span>Fullest disk</span><span>Load</span><span>Network</span><span>Uptime</span>
		{#if history}<span class="history">Last hour</span>{/if}
		{#if menu}<span></span>{/if}
	</div>
	<ul class="enter-list divide-y divide-line overflow-hidden rounded-lg border border-line">
		{@render children()}
	</ul>
</div>
