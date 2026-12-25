// Points at a bar of a check's past and at a chart of a host: the bar says what happened
// then, and every chart of the page shows the same moment.
// usage: E2E_USER=.. E2E_PASSWORD=.. bun e2e/history.mjs <base> <host id>
import { launch } from './chrome.mjs';

const [base, host] = process.argv.slice(2);
const chrome = await launch();
let failed = false;
const point = (what) => `(() => { const e = ${what}; const r = e.getBoundingClientRect();
	for (const type of ['pointerenter', 'mouseenter', 'mousemove']) e.dispatchEvent(new (type[0] === 'p' ? PointerEvent : MouseEvent)(type, { bubbles: type === 'mousemove', clientX: r.x + r.width / 2, clientY: r.y + r.height / 2 })); })()`;
try {
	const { goto, until, fill, click, has, js } = chrome;
	await goto(base);
	await until(has('Sign in'), 'sign-in page');
	await fill('Username', process.env.E2E_USER);
	await fill('Password', process.env.E2E_PASSWORD);
	await click('Sign in');
	await until(has('Settings'), 'signed in');

	await goto(`${base}/checks`);
	// Each check has a second strip that only phones show.
	const strips = `[...document.querySelectorAll('td [role=img]')].filter((s) => s.checkVisibility())`;
	await until(`${strips}.some((s) => s.querySelector('.bg-good, .bg-danger, .bg-warn'))`, 'bars with results');
	await until(`${strips}.every((s) => s.children.length === 30)`, '30 bars for each check');
	await js(point(`${strips}.flatMap((s) => [...s.children]).find((b) => b.querySelector('.bg-good, .bg-danger, .bg-warn'))`));
	await until(`/\\d+:\\d\\d [AP]M (answered|failed|\\d+)/.test(document.querySelector('table').innerText)`, 'a bar says what happened');
	for (const range of ['24h', '7d', '30d', '1y', '1h']) {
		await click(range);
		const words = { '24h': 'h ago', '7d': 'd ago', '30d': 'd ago', '1y': 'd ago', '1h': 'm ago' }[range];
		await until(`[...document.querySelectorAll('td')].some((c) => c.innerText.includes('${words}'))`, `range ${range}`);
	}

	await goto(`${base}/host/${host}`);
	await until(`document.querySelectorAll('.u-over').length > 3 && document.querySelectorAll('[role=meter] .dial').length === 6`, 'dials and charts');
	await js(point(`document.querySelector('.u-over')`));
	const times = `[...document.querySelectorAll('figure .shadow-xl > p:first-child')].map((p) => p.textContent)`;
	await until(`${times}.length === document.querySelectorAll('.u-over').length`, 'every chart shows its values');
	const seen = await js(times);
	const spread = (Math.max(...seen.map(Date.parse)) - Math.min(...seen.map(Date.parse))) / 1000;
	if (!(spread <= 60)) throw new Error(`charts are ${spread} s apart: ${seen}`);
	if (chrome.errors.length) throw new Error(`console: ${chrome.errors.join('\n')}`);
	console.log(`ok   ${seen.length} charts within ${spread} s, no console errors`);
} catch (e) {
	failed = true;
	console.log('FAIL', e.message.slice(0, 600));
} finally {
	chrome.close();
}
process.exit(failed ? 1 : 0);
