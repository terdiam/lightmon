<script>
	// A command with a secret in it: hidden until asked for, copied in full either way.
	import Button from './Button.svelte';

	/** `text` is the whole command, `secret` the part of it to hide. */
	let { text, secret, label = 'token' } = $props();

	let shown = $state(false);
	let outcome = $state('');
	let timer;

	const visible = $derived(shown ? text : text.replaceAll(secret, '•'.repeat(16)));

	async function copy() {
		clearTimeout(timer);
		try {
			await navigator.clipboard.writeText(text);
			outcome = 'Copied';
		} catch {
			outcome = `Copy failed: show the ${label} and select the text`;
		}
		timer = setTimeout(() => (outcome = ''), 4000);
	}
</script>

<div class="space-y-2">
	<pre class="rounded-md border border-line bg-surface p-3 text-xs break-all whitespace-pre-wrap">{visible}</pre>
	<div class="flex flex-wrap items-center gap-2">
		<Button icon={outcome === 'Copied' ? 'check' : 'copy'} onclick={copy}>Copy command</Button>
		<Button icon={shown ? 'eye-off' : 'eye'} onclick={() => (shown = !shown)}>{shown ? 'Hide' : 'Show'} {label}</Button>
		<!-- Beside the button: a live region inside one is not reliably announced. -->
		<span class="text-sm text-muted" role="status">{outcome}</span>
	</div>
</div>
