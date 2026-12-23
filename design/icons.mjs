// Writes design/icons/*.svg and a preview page from the one icon source.
// Run: bun design/icons.mjs
import { mkdirSync, writeFileSync } from 'node:fs';
import { ICONS } from '../web/src/lib/ui/icons.js';

const dir = new URL('./icons/', import.meta.url);
mkdirSync(dir, { recursive: true });
const svg = (body, size = 24) =>
	`<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;

for (const [name, body] of Object.entries(ICONS)) writeFileSync(new URL(`${name}.svg`, dir), svg(body) + '\n');

const names = Object.keys(ICONS);
const grid = (size) =>
	names.map((n) => `<figure>${svg(ICONS[n], size)}<figcaption>${n}</figcaption></figure>`).join('');
writeFileSync(
	new URL('preview.html', dir),
	`<!doctype html><meta charset="utf-8"><title>lightmon icons</title><style>
body{font:14px system-ui;margin:24px;color:#16202b;background:#fff}
div{display:grid;grid-template-columns:repeat(auto-fill,minmax(110px,1fr));gap:12px;padding:16px}
figure{margin:0;display:grid;justify-items:center;gap:6px}.dark{background:#131a22;color:#e6edf3}
</style><h1>lightmon icons</h1><p>${names.length} icons, 24px grid, 1.5px stroke, round caps and joins, currentColor.</p>
<div>${grid(24)}</div><div>${grid(48)}</div><div class="dark">${grid(24)}</div>\n`
);
writeFileSync(
	new URL('style-spec.json', dir),
	JSON.stringify(
		{ name: 'lightmon-icons', preset: 'clean', grid: 24, strokeWidth: 1.5, strokeLinecap: 'round', strokeLinejoin: 'round', cornerRadius: 2, padding: 2, iconCount: names.length, icons: names },
		null,
		2
	) + '\n'
);
console.log(`${names.length} icons written`);
