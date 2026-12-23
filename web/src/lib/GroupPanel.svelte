<script>
	// Adds a host group, or changes its name, icon and colour.
	import { COLORS, GROUP_ICONS, look } from './groups.js';
	import { call } from './session.svelte.js';
	import Field from './ui/Field.svelte';
	import GroupTag from './ui/GroupTag.svelte';
	import Icon from './ui/Icon.svelte';
	import SidePanel from './ui/SidePanel.svelte';

	/** `group` is absent for a new one. `ondone(message)` runs after saving. */
	let { group = undefined, ondone, onclose } = $props();

	// svelte-ignore state_referenced_locally
	let form = $state({ name: group?.name ?? '', ...look(group) });
	const CHOICE = 'grid h-11 cursor-pointer place-content-center rounded-md border border-line hover:border-muted has-checked:border-accent has-checked:bg-accent/10 has-checked:ring-1 has-checked:ring-accent has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-accent';

	async function save() {
		await call(group ? 'update_group' : 'create_group', { id: group?.id, ...form }).catch((e) => {
			throw e.status === 409 ? new Error('Another group already has this name.') : e;
		});
		await ondone(group ? 'Group saved.' : 'Group created.');
	}
</script>

<SidePanel title={group ? 'Edit group' : 'Add group'} submit={group ? 'Save group' : 'Add group'} icon={group ? 'save' : 'plus'} onsubmit={save} {onclose}>
	<p class="rounded-md border border-line bg-page p-3 font-medium" aria-hidden="true"><GroupTag group={{ ...form, name: form.name || 'Group name' }} tile /></p>
	<Field label="Name" maxlength="64" autocomplete="off" required autofocus bind:value={form.name} />
	<fieldset class="text-sm">
		<legend class="mb-1 font-medium">Colour</legend>
		<div class="grid grid-cols-7 gap-2 max-sm:grid-cols-4">
			{#each Object.entries(COLORS) as [value, label] (value)}
				<label class={CHOICE} title={label}>
					<input class="sr-only" type="radio" name="color" {value} aria-label={label} bind:group={form.color} />
					<span class="size-5 rounded-full forced-color-adjust-none" style:background="var(--group-{value})"></span>
				</label>
			{/each}
		</div>
	</fieldset>
	<fieldset class="text-sm">
		<legend class="mb-1 font-medium">Icon</legend>
		<div class="grid grid-cols-8 gap-2 max-sm:grid-cols-4" style:color="var(--group-{form.color})">
			{#each Object.entries(GROUP_ICONS) as [value, label] (value)}
				<label class={CHOICE} title={label}>
					<input class="sr-only" type="radio" name="icon" {value} aria-label={label} bind:group={form.icon} />
					<Icon name={value} />
				</label>
			{/each}
		</div>
	</fieldset>
</SidePanel>
