import { expect, test } from 'bun:test';
import { readdirSync, readFileSync } from 'node:fs';
import { COLORS, GROUP_ICONS, look } from './groups.js';
import { ICONS } from './ui/icons.js';

const SRC = `${import.meta.dir}/..`;
const files = readdirSync(SRC, { recursive: true }).filter((f) => f.endsWith('.svelte'));

test('every icon and group colour in use exists', () => {
	const missing = new Set(Object.keys(GROUP_ICONS).filter((name) => !ICONS[name]));
	for (const file of files) {
		// Icon names written out in markup or option lists.
		for (const [, name] of readFileSync(`${SRC}/${file}`, 'utf8').matchAll(/(?:<Icon name=|\bicon=|\bicon: )["']([a-z-]+)["']/g)) {
			if (!ICONS[name]) missing.add(`${file}: ${name}`);
		}
	}
	expect([...missing]).toEqual([]);
	const css = readFileSync(`${SRC}/app.css`, 'utf8');
	expect(Object.keys(COLORS).filter((c) => !css.includes(`--group-${c}:`))).toEqual([]);
});

test('an unknown look becomes the default', () => {
	expect(look({ icon: 'constructor', color: 'nope' })).toEqual({ icon: 'cluster', color: 'gray' });
	expect(look({ icon: 'cloud', color: 'teal' })).toEqual({ icon: 'cloud', color: 'teal' });
});
