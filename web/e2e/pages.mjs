// Opens real pages signed in as an admin and takes pictures, wide, narrow, light
// and dark. Fails on console errors and sideways scrolling.
// usage: E2E_USER=.. E2E_PASSWORD=.. bun e2e/pages.mjs <base> <out dir> <path#Tab>...
import { launch } from './chrome.mjs';

const [base, out, ...pages] = process.argv.slice(2);
const chrome = await launch();
let failed = false;
try {
	const { goto, until, fill, click, has, shot, js } = chrome;
	await goto(base);
	await until(has('Sign in'), 'sign-in page');
	await fill('Username', process.env.E2E_USER);
	await fill('Password', process.env.E2E_PASSWORD);
	await click('Sign in');
	await until(has('Settings'), 'signed in');
	for (const page of pages) {
		const [path, tab] = page.split('#');
		await goto(base + path);
		await until(`document.readyState === 'complete' && !document.body.innerText.includes('Loading…') && !!document.querySelector('h1')`, page);
		if (tab) {
			await until(`[...document.querySelectorAll('label,button')].some((e) => e.textContent.trim() === ${JSON.stringify(tab)})`, `tab ${tab}`);
			await js(`[...document.querySelectorAll('label,button')].find((e) => e.textContent.trim() === ${JSON.stringify(tab)}).click()`);
			await Bun.sleep(300);
			await until(`!document.body.innerText.includes('Loading…')`, `${tab} loaded`);
		}
		await Bun.sleep(600);
		const name = `${out}/${(path.replaceAll('/', '-').slice(1) || 'home') + (tab ? `-${tab.toLowerCase().replaceAll(' ', '-')}` : '')}`;
		for (const [suffix, width, scheme] of [['', 1400, 'dark'], ['-light', 1400, 'light'], ['-narrow', 390, 'dark']]) {
			const overflow = await shot(`${name}${suffix}.png`, width, scheme);
			if (overflow > 0) throw new Error(`${page} scrolls sideways by ${overflow}px at ${width}`);
		}
	}
	if (chrome.errors.length) throw new Error(`console: ${chrome.errors.join('\n')}`);
	console.log('ok   no console errors, no sideways scroll');
} catch (e) {
	failed = true;
	console.log('FAIL', e.message);
} finally {
	chrome.close();
}
process.exit(failed ? 1 : 0);
