<script>
	// Where vulnerability data comes from, on the settings page.
	import { onMount } from 'svelte';
	import { when } from '../format.js';
	import { call } from '../session.svelte.js';
	import Button from '../ui/Button.svelte';
	import RadioGroup from '../ui/RadioGroup.svelte';
	import SettingsSection from '../ui/SettingsSection.svelte';
	import { release } from './severity.js';

	const SOURCES = [
		{ value: 'download', label: 'Download', icon: 'download', hint: 'All data of the distributions in use, once a day. Nothing about your hosts leaves this server.' },
		{ value: 'api', label: 'Ask OSV.dev', icon: 'globe', hint: 'Less to download. Sends names and versions of the installed packages to Google, without host names.' },
		{ value: 'off', label: 'Off', icon: 'offline', hint: 'Do not look for vulnerabilities.' }
	];
	let source = $state(null);
	let feeds = $state([]);
	let status = $state('');
	let problem = $state('');

	async function load() {
		const answer = await call('security_overview');
		[source, feeds] = [answer.source, answer.feeds];
	}
	onMount(() => load().catch((e) => (problem = e.message)));

	async function save(event) {
		event.preventDefault();
		status = problem = '';
		try {
			await call('set_vulnerability_source', { source });
			await load();
			status = 'Source saved.';
		} catch (e) {
			problem = e.message;
		}
	}
</script>

<SettingsSection title="Vulnerability data" icon="critical" hint="What the packages of the hosts are compared with. It comes from OSV.dev, and the list of what is used in attacks from CISA." {status} {problem}>
	{#if source}
		<form class="space-y-4" onsubmit={save}>
			<RadioGroup legend="Source" options={SOURCES} bind:value={source} />
			{#if feeds.length}
				<ul class="space-y-1 text-sm text-muted">
					{#each feeds as f (f.release)}
						<li>{f.release === 'kev' ? 'Used in attacks (CISA)' : release(f.release)}: {f.advisories.toLocaleString()} entries, {f.fetched ? `from ${when(f.fetched)}` : 'not here yet'}{f.busy ? ', on its way' : ''}{#if f.error}, <span class="text-danger">{f.error}</span>{/if}</li>
					{/each}
				</ul>
			{/if}
			<Button type="submit" icon="save">Save source</Button>
		</form>
	{/if}
</SettingsSection>
