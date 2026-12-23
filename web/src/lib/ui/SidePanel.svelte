<script>
	/**
	 * A form that slides in from the right over the page. Mount it to open it.
	 * `onsubmit` does the work: when it throws, the message is shown here; when it returns
	 * `false`, the panel stays open. `onclose` runs after it slid out: unmount it there.
	 * Without `submit` (the button's text) there is only a close button.
	 */
	import Button from './Button.svelte';
	import Icon from './Icon.svelte';

	let { title, submit = undefined, icon = 'save', onsubmit = undefined, onclose, children } = $props();

	const id = $props.id();
	let dialog = $state();
	let problem = $state('');
	let busy = $state(false);

	$effect(() => dialog.showModal());

	async function send(event) {
		event.preventDefault();
		if (busy) return;
		problem = '';
		busy = true;
		try {
			if ((await onsubmit()) !== false) dialog.close();
		} catch (e) {
			problem = e.message;
		}
		busy = false;
	}
	async function closed() {
		await Promise.allSettled(dialog.getAnimations().map((a) => a.finished));
		onclose();
	}
</script>

<dialog bind:this={dialog} class="panel" aria-labelledby={id} onclose={closed}>
	<form class="flex min-h-full flex-col" onsubmit={send}>
		<header class="sticky top-0 z-10 flex items-center gap-3 border-b border-line bg-surface px-5 py-3">
			<h1 {id} class="min-w-0 flex-1 truncate text-lg font-semibold">{title}</h1>
			<button class="grid size-9 cursor-pointer place-content-center rounded-md text-muted hover:bg-line hover:text-ink pointer-coarse:size-11" type="button" aria-label="Close" onclick={() => dialog.close()}><Icon name="close" /></button>
		</header>
		<div class="flex-1 space-y-5 p-5">{@render children()}</div>
		<footer class="sticky bottom-0 z-10 border-t border-line bg-surface px-5 py-3">
			<p class="text-sm text-danger not-empty:mb-3" role="alert">{problem}</p>
			<div class="flex justify-end gap-2">
				<Button onclick={() => dialog.close()}>{submit ? 'Cancel' : 'Close'}</Button>
				{#if submit}<Button variant="primary" type="submit" {icon} {busy}>{submit}</Button>{/if}
			</div>
		</footer>
	</form>
</dialog>
