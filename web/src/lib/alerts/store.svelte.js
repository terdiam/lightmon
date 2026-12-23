// Open and recent alerts, shared by the menu badge, the alerts page and host pages.
import { call } from '#lib/session.svelte.js';

export const alerts = $state({ list: null, error: '' });

export async function refreshAlerts() {
	try {
		alerts.list = await call('alerts');
		alerts.error = '';
	} catch (e) {
		alerts.error = e.message;
	}
}

export const firing = () => (alerts.list ?? []).filter((a) => a.status === 'firing');
/** What still needs somebody: not acknowledged and not silenced. */
export const waiting = () => firing().filter((a) => !a.acked && !a.silenced);
