/**
 * Puts lines of `[time, value]` points on one time axis, the way uPlot wants it:
 * `[times, ...values]`. A line is broken (null) where it misses more than one of its
 * own readings, not where only another line has one (undefined).
 */
export function align(lines, step) {
	const maps = lines.map((points) => {
		const between = points.slice(1).map((p, i) => p[0] - points[i][0]).sort((a, b) => a - b);
		const usual = Math.max(step, between[between.length >> 1] ?? 0);
		const values = new Map(points);
		points.forEach(([time], i) => {
			const next = points[i + 1]?.[0];
			if (next - time > usual * 2.5) values.set(time + usual, null);
		});
		return values;
	});
	const times = [...new Set(maps.flatMap((m) => [...m.keys()]))].sort((a, b) => a - b);
	return [times, ...maps.map((m) => times.map((t) => m.get(t)))];
}
