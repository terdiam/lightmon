export function bytes(value) {
	if (value == null) return '–';
	const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'];
	const i = value < 1 ? 0 : Math.min(Math.floor(Math.log2(value) / 10), units.length - 1);
	return `${(value / 1024 ** i).toFixed(i ? 1 : 0)} ${units[i]}`;
}
export const rate = (value) => (value == null ? '–' : `${bytes(value)}/s`);
export const percent = (value) => (value == null ? '–' : `${value.toFixed(1)}%`);
export const number = (value) => (value == null ? '–' : value.toFixed(2));
export function uptime(seconds) {
	const days = Math.floor(seconds / 86400);
	const hours = Math.floor((seconds % 86400) / 3600);
	return days ? `${days}d ${hours}h` : `${hours}h ${Math.floor((seconds % 3600) / 60)}m`;
}
export const when = (epoch) => (epoch ? new Date(epoch * 1000).toLocaleString() : 'never');
const UNITS = { celsius: '°C', rpm: 'rpm', volt: 'V', watt: 'W', ampere: 'A', percent: '%' };
/** A hardware sensor's value with its unit. */
export const reading = (value, kind) => (value == null ? '–' : `${kind === 'rpm' ? value.toFixed(0) : +value.toFixed(kind === 'volt' ? 2 : 1)} ${UNITS[kind]}`);
export const celsius = (value) => reading(value, 'celsius');
