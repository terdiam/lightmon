<script>
	// The account button and its menu: photo, theme, settings, sign out.
	import Avatar from './Avatar.svelte';
	import Icon from './Icon.svelte';
	import Segmented from './Segmented.svelte';
	import { squarePhoto } from './photo.js';
	import { setTheme, theme } from './theme.svelte.js';

	/** `onphoto(dataUrlOrNull)` saves the photo. */
	let { user, onphoto, settingsHref, onsignout, compact = false } = $props();

	const id = $props.id();
	let menu = $state();
	let choice = $state(theme.choice);
	let error = $state('');
	$effect(() => setTheme(choice));

	async function upload(event) {
		const file = event.currentTarget.files?.[0];
		event.currentTarget.value = '';
		if (!file) return;
		error = '';
		try {
			await onphoto(await squarePhoto(file));
		} catch {
			error = 'That picture could not be used. Try a JPEG or PNG.';
		}
	}

	const item = 'flex min-h-9 w-full cursor-pointer items-center gap-3 rounded-md px-3 text-left text-sm hover:bg-line pointer-coarse:min-h-11';
</script>

<button class="flex min-h-11 w-full cursor-pointer items-center gap-3 rounded-lg p-1.5 text-left hover:bg-line" type="button" popovertarget="{id}-menu" aria-label="Account menu for {user.username}" style:anchor-name="--{id}">
	<Avatar name={user.username} src={user.avatar} />
	<span class="min-w-0 flex-1 {compact ? 'hidden' : 'max-md:hidden'}">
		<span class="block truncate text-sm font-semibold">{user.username}</span>
		<span class="block text-xs text-muted capitalize">{user.role}</span>
	</span>
	<Icon name="chevrons-up-down" size={16} class="text-muted {compact ? 'hidden' : 'max-md:hidden'}" />
</button>

<div bind:this={menu} id="{id}-menu" popover class="pop menu card w-64 p-2 text-ink shadow-xl" style:position-anchor="--{id}">
	<div class="flex items-center gap-3 border-b border-line px-2 pt-1 pb-3">
		<Avatar name={user.username} src={user.avatar} size={48} />
		<div class="min-w-0">
			<p class="truncate font-semibold">{user.username}</p>
			<p class="text-xs text-muted capitalize">{user.role}</p>
		</div>
	</div>
	<div class="py-1">
		<label class="{item} focus-within:outline-2 focus-within:outline-accent">
			<Icon name="camera" size={16} />{user.avatar ? 'Change photo' : 'Add photo'}
			<input class="sr-only" type="file" accept="image/png,image/jpeg,image/webp" onchange={upload} />
		</label>
		{#if user.avatar}
			<button class={item} type="button" onclick={() => onphoto(null)}><Icon name="trash" size={16} />Remove photo</button>
		{/if}
		<a class={item} href={settingsHref} onclick={() => menu.hidePopover()}><Icon name="settings" size={16} />Account settings</a>
		<p class="text-sm text-danger" role="alert">{error}</p>
	</div>
	<div class="border-t border-line px-3 py-2">
		<p class="mb-1 text-xs text-muted">Theme</p>
		<Segmented label="Theme" options={[['system', 'System'], ['light', 'Light'], ['dark', 'Dark']]} bind:value={choice} />
	</div>
	<div class="border-t border-line pt-1">
		<button class="{item} text-danger" type="button" onclick={() => (menu.hidePopover(), onsignout())}><Icon name="sign-out" size={16} />Sign out</button>
	</div>
</div>

<style>
	/* Above the button where anchoring works; otherwise the popover's default centre. */
	@supports (position-area: top) {
		.menu {
			inset: auto;
			margin: 4px;
			position-area: top span-right;
			position-try-fallbacks: flip-block, flip-inline, flip-block flip-inline;
		}
	}
</style>
