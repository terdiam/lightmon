<script>
	// Side navigation on wide screens (collapsible), a scrolling top bar on narrow ones.
	import Icon from './Icon.svelte';
	import UserMenu from './UserMenu.svelte';

	/**
	 * `items`: `{ id, label, icon, href, group?, badge?, children? }`; `children` are pages under it, folded away until asked for.
	 * `account` is passed to the user menu.
	 */
	let { items, current, user, account, children } = $props();

	const KEY = 'lightmon-nav';
	let collapsed = $state(localStorage.getItem(KEY) === 'collapsed');

	/** Entries the reader folded or unfolded; else one is open while its pages are in use. */
	let toggled = $state({});

	function toggle() {
		collapsed = !collapsed;
		localStorage.setItem(KEY, collapsed ? 'collapsed' : 'open');
	}

	// On narrow screens the bar scrolls sideways: keep the current page in view.
	let bar = $state();
	$effect(() => {
		if (current) bar.querySelector('[aria-current="page"]')?.scrollIntoView({ block: 'nearest', inline: 'center' });
	});

	// Labels stay readable to screen readers when the rail hides them.
	let text = $derived(collapsed ? 'md:sr-only' : '');
</script>

<div class="min-h-dvh md:grid {collapsed ? 'md:grid-cols-[4.25rem_minmax(0,1fr)]' : 'md:grid-cols-[14rem_minmax(0,1fr)]'}">
	<nav class="flex items-center gap-1 border-b border-line bg-surface p-2 md:sticky md:top-0 md:h-dvh md:flex-col md:items-stretch md:border-r md:border-b-0 md:p-2.5" aria-label="Main">
		<div class="flex items-center gap-2 md:mb-2 {collapsed ? 'md:flex-col' : ''}">
			<span class="grid size-9 shrink-0 place-content-center rounded-lg bg-accent text-on-accent"><Icon name="logo" size={24} /></span>
			<strong class="text-lg max-md:hidden {text}">lightmon</strong>
			<button class="ml-auto hidden size-8 cursor-pointer place-content-center rounded-md text-muted hover:bg-line hover:text-ink md:grid {collapsed ? 'md:ml-0' : ''}" type="button" aria-label={collapsed ? 'Expand menu' : 'Collapse menu'} title={collapsed ? 'Expand menu' : 'Collapse menu'} aria-expanded={!collapsed} onclick={toggle}>
				<Icon name="panel" size={18} />
			</button>
		</div>

		<div bind:this={bar} class="flex min-w-0 flex-1 gap-1 overflow-x-auto md:flex-col md:overflow-x-hidden md:overflow-y-auto">
			{#snippet link(entry, active, className = '')}
				{const classes = $derived(`relative flex min-h-9 shrink-0 cursor-pointer items-center gap-3 rounded-lg px-3 text-left text-sm whitespace-nowrap transition-colors pointer-coarse:min-h-11 ${active ? 'bg-accent/15 font-semibold text-accent' : 'text-muted hover:bg-line hover:text-ink'} ${className}`)}
				<a class={classes} href={entry.href} title={entry.label} aria-current={current === entry.id ? 'page' : undefined}>
					<Icon name={entry.icon} size={18} />
					<span class={text}>{entry.label}</span>
					{#if entry.badge}
						<span class="ml-auto rounded-full bg-danger px-1.5 text-xs font-semibold text-surface {collapsed ? 'md:absolute md:top-0 md:right-0' : ''}">{entry.badge}</span>
					{/if}
				</a>
			{/snippet}
			{#each items as entry, i (entry.id)}
				{#if entry.group && entry.group !== items[i - 1]?.group}
					<p class="px-3 pt-3 pb-1 text-xs font-medium text-muted max-md:hidden {collapsed ? 'md:hidden' : ''}">{entry.group}</p>
				{/if}
				{#if entry.children?.length}
					{const inside = $derived(entry.children.some((c) => c.id === current))}
					<!-- The icon rail has no room for the arrow, so there they are always shown. -->
					{const open = $derived(collapsed || (toggled[entry.id] ?? (inside || current === entry.id)))}
					<div class="relative flex shrink-0 flex-col">
						{@render link(entry, current === entry.id || (inside && !open), collapsed ? '' : 'pr-11')}
						{#if !collapsed}
							<button class="absolute inset-y-0 right-0 grid w-10 cursor-pointer place-content-center rounded-lg text-muted hover:text-ink" type="button" aria-label="Pages under {entry.label}" aria-expanded={open} onclick={() => (toggled[entry.id] = !open)}>
								<Icon name="chevron-right" size={16} class="transition-transform {open ? 'rotate-180 md:rotate-90' : 'md:rotate-0'}" />
							</button>
						{/if}
					</div>
					{#if open}
						{#each entry.children as child (child.id)}
							{@render link(child, current === child.id, collapsed ? '' : 'md:ml-6')}
						{/each}
					{/if}
				{:else}
					{@render link(entry, current === entry.id)}
				{/if}
			{/each}
		</div>

		<div class="md:border-t md:border-line md:pt-2">
			<UserMenu {user} compact={collapsed} {...account} />
		</div>
	</nav>
	<main class="w-full min-w-0 p-3 md:p-5">
		<!-- Re-created per page so each one enters. -->
		{#key current}
			<div class="enter space-y-4">{@render children()}</div>
		{/key}
	</main>
</div>
