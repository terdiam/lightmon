// Search, per-column filters and sorting for Table.svelte.
// A column is `{ label, value: (row) => string | number, filter?: boolean, order?: (row) => number }`;
// `order` is for words that do not sort by the alphabet.

const text = (column, row) => String(column.value(row) ?? '');

/** Distinct values of one column, for its filter list. */
export const choices = (rows, column) => [...new Set(rows.map((row) => text(column, row)))].sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));

/** The rows that match the search and every chosen filter, in the chosen order. */
export function arrange(rows, columns, { query = '', filters = {}, sort = undefined } = {}) {
	const needle = query.trim().toLowerCase();
	const found = rows.filter(
		(row) =>
			columns.every((c) => !c.filter || !filters[c.label] || text(c, row) === filters[c.label]) &&
			(!needle || columns.some((c) => text(c, row).toLowerCase().includes(needle)))
	);
	const by = columns.find((c) => c.label === sort?.key);
	if (!by) return found;
	const direction = sort.down ? -1 : 1;
	const key = by.order ?? by.value;
	return found.sort((a, b) => {
		const [x, y] = [key(a), key(b)];
		return direction * (typeof x === 'number' && typeof y === 'number' ? x - y : text(by, a).localeCompare(text(by, b), undefined, { numeric: true }));
	});
}
