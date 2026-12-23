// Light, dark or follow the system. app.css maps data-theme to color-scheme.
const KEY = 'lightmon-theme';
const read = () => {
	try {
		return localStorage.getItem(KEY) ?? 'system';
	} catch {
		return 'system'; // storage blocked
	}
};

export const theme = $state({ choice: read() });

function apply() {
	document.documentElement.dataset.theme = theme.choice;
}
apply();

export function setTheme(choice) {
	theme.choice = choice;
	apply();
	try {
		localStorage.setItem(KEY, theme.choice);
	} catch {
		// Still applies to this visit.
	}
}
