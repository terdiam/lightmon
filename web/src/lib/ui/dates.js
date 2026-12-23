// Calendar dates as 'YYYY-MM-DD' strings: no time of day, so no time zone drift.
const pad = (n) => String(n).padStart(2, '0');

export const toISO = (date) => `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;

/** Local midnight of that day. */
export function fromISO(iso) {
	const [y, m, d] = iso.split('-').map(Number);
	return new Date(y, m - 1, d);
}

export function addDays(iso, days) {
	const date = fromISO(iso);
	date.setDate(date.getDate() + days);
	return toISO(date);
}

/** Same day in another month, clamped: 31 January + 1 month is the end of February. */
export function addMonths(iso, months) {
	const date = fromISO(iso);
	const day = date.getDate();
	date.setDate(1);
	date.setMonth(date.getMonth() + months);
	date.setDate(Math.min(day, new Date(date.getFullYear(), date.getMonth() + 1, 0).getDate()));
	return toISO(date);
}

/** Weeks (Monday first) of the month holding `iso`; days outside it are null. */
export function monthGrid(iso) {
	const first = fromISO(iso);
	first.setDate(1);
	const lead = (first.getDay() + 6) % 7;
	const days = new Date(first.getFullYear(), first.getMonth() + 1, 0).getDate();
	const cells = [...Array(lead).fill(null), ...Array.from({ length: days }, (_, i) => toISO(new Date(first.getFullYear(), first.getMonth(), i + 1)))];
	while (cells.length % 7) cells.push(null);
	return Array.from({ length: cells.length / 7 }, (_, w) => cells.slice(w * 7, w * 7 + 7));
}

/** Page numbers to show, with null standing for a gap. */
export function pageList(page, pages) {
	const wanted = [...new Set([1, page - 1, page, page + 1, pages])].filter((n) => n >= 1 && n <= pages).sort((a, b) => a - b);
	return wanted.flatMap((n, i) => {
		const gap = n - (wanted[i - 1] ?? 0);
		return gap === 1 ? [n] : gap === 2 ? [n - 1, n] : [null, n];
	});
}
