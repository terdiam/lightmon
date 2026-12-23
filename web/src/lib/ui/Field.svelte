<script>
	// Text input or textarea with label, icon, hint, error and counter.
	import Icon from './Icon.svelte';

	/** `type="textarea"` renders a textarea; `type="password"` gets a show button. */
	let { label, value = $bindable(), type = 'text', icon = undefined, hint = '', error = '', class: className = '', ...rest } = $props();

	const id = $props.id();
	let show = $state(false);
	let described = $derived([hint && `${id}-hint`, error && `${id}-error`].filter(Boolean).join(' ') || undefined);
</script>

<div class="flex flex-col gap-1 text-sm {className}">
	<label for={id} class="font-medium">{label}</label>
	<div class="relative flex">
		{#if icon}<Icon name={icon} size={18} class="pointer-events-none absolute top-2.25 left-3 text-muted" />{/if}
		{#if type === 'textarea'}
			<textarea {id} class="field min-h-24 w-full py-2.5 field-sizing-content {icon ? 'pl-10' : ''}" aria-describedby={described} aria-invalid={error ? true : undefined} bind:value {...rest}></textarea>
		{:else}
			<input
				{id}
				class="field w-full {icon ? 'pl-10' : ''} {type === 'password' ? 'pr-11' : ''}"
				type={type === 'password' && show ? 'text' : type}
				aria-describedby={described}
				aria-invalid={error ? true : undefined}
				bind:value={() => value, (v) => (value = v)}
				{...rest}
			/>
		{/if}
		{#if type === 'password'}
			<button class="absolute top-0.5 right-0.5 grid size-8 cursor-pointer place-content-center rounded-md text-muted" type="button" aria-label="Show {label.toLowerCase()}" aria-pressed={show} onclick={() => (show = !show)}>
				<Icon name={show ? 'eye-off' : 'eye'} size={18} />
			</button>
		{/if}
	</div>
	{#if error || hint || (rest.maxlength && type === 'textarea')}
	<div class="flex gap-2">
		{#if error}
			<p id="{id}-error" class="flex items-center gap-1 text-danger"><Icon name="warning" size={14} />{error}</p>
		{:else if hint}
			<p id="{id}-hint" class="text-muted">{hint}</p>
		{/if}
		{#if rest.maxlength && type === 'textarea'}<span class="ml-auto text-muted tabular-nums">{value?.length ?? 0}/{rest.maxlength}</span>{/if}
	</div>
	{/if}
</div>
