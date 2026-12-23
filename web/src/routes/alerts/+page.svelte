<script>
	import { onMount } from 'svelte';
	import AlertList from '#lib/alerts/AlertList.svelte';
	import Channels from '#lib/alerts/Channels.svelte';
	import { page } from '$app/state';
	import FromAnomalies from '#lib/alerts/FromAnomalies.svelte';
	import Delivery from '#lib/alerts/Delivery.svelte';
	import History from '#lib/alerts/History.svelte';
	import Maintenance from '#lib/alerts/Maintenance.svelte';
	import Rules from '#lib/alerts/Rules.svelte';
	import { alerts, firing, refreshAlerts, waiting } from '#lib/alerts/store.svelte.js';
	import { call, isAdmin } from '#lib/session.svelte.js';
	import PageHeader from '#lib/ui/PageHeader.svelte';
	import Segmented from '#lib/ui/Segmented.svelte';

	const TABS = [
		['active', 'Active'],
		['maintenance', 'Maintenance'],
		...(isAdmin() ? [['rules', 'Rules'], ['channels', 'Channels'], ['delivery', 'Delivery']] : []),
		['history', 'History']
	];
	const linked = page.url.hash.slice(1);
	let tab = $state(TABS.some(([key]) => key === linked) ? linked : 'active');
	let data = $state(null);
	let status = $state('');
	let problem = $state('');

	async function load() {
		const names = ['silences', 'hosts', 'groups', ...(isAdmin() ? ['rules', 'channels', 'alert_settings', 'anomaly_settings', 'notifications'] : [])];
		const answers = await Promise.all([...names.map((name) => call(name)), refreshAlerts()]);
		data = Object.fromEntries(names.map((name, i) => [name, answers[i]]));
	}
	onMount(() => load().catch((e) => (problem = e.message)));

	/** For the panels, which show a failure themselves. */
	async function commit(work, done) {
		status = problem = '';
		await work();
		await load();
		status = done;
	}
	async function run(work, done) {
		try {
			await commit(work, done);
		} catch (e) {
			problem = e.message;
			// Show again what is really stored.
			load().catch(() => {});
		}
	}
	const open = (next) => ((tab = next), (status = problem = ''));
	let past = $derived((alerts.list ?? []).filter((a) => a.status === 'resolved'));
</script>

<PageHeader title="Alerts" subtitle={alerts.list ? `${firing().length} open, ${waiting().length} waiting for somebody` : undefined} {status} problem={problem || alerts.error}>
	<Segmented label="Section" options={TABS} bind:value={() => tab, open} />
</PageHeader>

{#if data && alerts.list}
	{#key tab}
		<div class="enter space-y-4">
			{#if tab === 'active'}
				{#if isAdmin() && !data.channels.some((c) => c.enabled)}
					<p class="card">Alerts are only shown here: no channel is set up. <button class="cursor-pointer text-accent underline" type="button" onclick={() => open('channels')}>Add a channel</button> to get messages.</p>
				{/if}
				<AlertList list={firing()} />
				{#if !firing().length}<p class="card text-muted">Nothing is wrong right now.</p>{/if}
			{:else if tab === 'maintenance'}
				<Maintenance {...data} {run} {commit} />
			{:else if tab === 'rules'}
				<Rules {...data} {run} {commit} />
			{:else if tab === 'channels'}
				<Channels channels={data.channels} {run} {commit} />
			{:else if tab === 'delivery'}
				<Delivery settings={data.alert_settings} channels={data.channels} {run} />
				<FromAnomalies settings={data.anomaly_settings} channels={data.channels} {run} />
			{:else}
				<History {past} notifications={data.notifications ?? null} />
			{/if}
		</div>
	{/key}
{:else if !problem}
	<p class="text-muted">Loading…</p>
{/if}
