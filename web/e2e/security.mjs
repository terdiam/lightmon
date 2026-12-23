// Opens a vulnerability and a host in the side panel, then switches the source of the data.
// usage: E2E_USER=.. E2E_PASSWORD=.. bun e2e/security.mjs <base> <out dir> <source label>
import { launch } from './chrome.mjs';

const [base, out, source] = process.argv.slice(2);
const chrome = await launch();
let failed = false;
try {
	const { goto, until, fill, click, has, text, shot, js } = chrome;
	await goto(base);
	await until(has('Sign in'), 'sign-in page');
	await fill('Username', process.env.E2E_USER);
	await fill('Password', process.env.E2E_PASSWORD);
	await click('Sign in');
	await until(has('Settings'), 'signed in');
	for (const [tab, label] of [['vulnerabilities', 'Vulnerabilities'], ['hosts', 'Security of the hosts']]) {
		// A new hash alone does not load the page again.
		await goto(`${base}/audit`);
		await goto(`${base}/security#${tab}`);
		const first = `document.querySelector('[aria-label="${label}"] tbody button')`;
		await until(`!!${first}`, tab);
		await js(`${first}.click()`);
		await until(`!!document.querySelector('dialog[open]') && !document.querySelector('dialog').innerText.includes('Loading')`, 'panel');
		await Bun.sleep(500);
		for (const [suffix, width, scheme] of [['', 1400, 'dark'], ['-narrow', 390, 'light']]) await shot(`${out}/security-panel-${tab}${suffix}.png`, width, scheme);
	}
	await goto(`${base}/settings`);
	await until(text('Vulnerability data'), 'source setting');
	await js(`[...document.querySelectorAll('label')].find((l) => l.textContent.includes(${JSON.stringify(source)})).click()`);
	await click('Save source');
	await until(text('Source saved.'), `source is ${source}`);
	if (chrome.errors.length) throw new Error(`console: ${chrome.errors.join('\n')}`);
	console.log('ok   no console errors');
} catch (e) {
	failed = true;
	console.log('FAIL', e.message);
} finally {
	chrome.close();
}
process.exit(failed ? 1 : 0);
