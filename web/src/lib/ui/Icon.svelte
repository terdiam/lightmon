<script>
	import { ICONS } from './icons.js';

	/** Decorative unless `label` is given. */
	let { name, size = 20, label = undefined, class: className = '' } = $props();
</script>

<svg
	class="shrink-0 {className}"
	width={size}
	height={size}
	viewBox="0 0 24 24"
	fill="none"
	stroke="currentColor"
	stroke-width="1.5"
	stroke-linecap="round"
	stroke-linejoin="round"
	role={label ? 'img' : undefined}
	aria-label={label}
	aria-hidden={label ? undefined : 'true'}
>
	<!-- Static strings from icons.js, never user input. -->
	{@html ICONS[name]}
</svg>
