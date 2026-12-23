// Small headless Chrome driver over the DevTools protocol, for the e2e scripts.
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const CHROME = process.env.CHROME ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';

export async function launch() {
	const dir = mkdtempSync(join(tmpdir(), 'lightmon-e2e-'));
	const process_ = Bun.spawn([CHROME, '--headless=new', '--remote-debugging-port=9333', `--user-data-dir=${dir}`, '--window-size=1400,900', 'about:blank'], { stderr: 'ignore', stdout: 'ignore' });
	let target;
	for (let i = 0; i < 100 && !target; i++) {
		await Bun.sleep(100);
		target = await fetch('http://127.0.0.1:9333/json/list').then((r) => r.json()).then((l) => l.find((t) => t.type === 'page')).catch(() => null);
	}
	const ws = new WebSocket(target.webSocketDebuggerUrl);
	await new Promise((ok) => (ws.onopen = ok));
	const waiting = new Map();
	/** Uncaught exceptions and console errors; a clean run leaves it empty. */
	const errors = [];
	let id = 0;
	ws.onmessage = ({ data }) => {
		const m = JSON.parse(data);
		if (m.id) waiting.get(m.id)(m);
		else if (m.method === 'Runtime.exceptionThrown') errors.push(m.params.exceptionDetails.exception?.description ?? 'exception');
		else if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error') errors.push(m.params.args.map((a) => a.value ?? a.description).join(' '));
	};
	const send = (method, params = {}) =>
		new Promise((ok, no) => {
			waiting.set(++id, (m) => (m.error ? no(new Error(`${method}: ${m.error.message}`)) : ok(m.result)));
			ws.send(JSON.stringify({ id, method, params }));
		});
	const js = async (expression) => {
		const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
		if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description);
		return r.result.value;
	};
	const until = async (expression, what, seconds = 12) => {
		for (let i = 0; i < seconds * 10; i++) {
			if (await js(expression).catch(() => false)) return console.log('ok  ', what);
			await Bun.sleep(100);
		}
		throw new Error(`${what}\n${await js('location.href + "\\n" + document.body.innerText.slice(0, 1200)')}`);
	};
	await send('Runtime.enable');
	await send('Page.enable');
	return {
		send, js, until, errors,
		goto: (url) => send('Page.navigate', { url }),
		text: (s) => `document.body.innerText.includes(${JSON.stringify(s)})`,
		has: (s) => `[...document.querySelectorAll('button,a')].some((b) => b.textContent.trim() === ${JSON.stringify(s)})`,
		click: (s) => js(`[...document.querySelectorAll('button,a')].find((b) => b.textContent.trim() === ${JSON.stringify(s)} || b.getAttribute('aria-label') === ${JSON.stringify(s)}).click()`),
		fill: (label, value) =>
			js(`(() => { const l = [...document.querySelectorAll('label')].find((l) => l.textContent.trim().startsWith(${JSON.stringify(label)}));
				l.control.value = ${JSON.stringify(value)}; l.control.dispatchEvent(new Event('input', { bubbles: true })); l.control.dispatchEvent(new Event('change', { bubbles: true })); })()`),
		clearCookies: () => send('Network.clearBrowserCookies'),
		/** Full-page picture. `scheme` is light or dark. Returns horizontal overflow in pixels. */
		async shot(path, width = 1400, scheme = 'dark') {
			await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: scheme }, { name: 'prefers-reduced-motion', value: 'reduce' }] });
			await send('Emulation.setDeviceMetricsOverride', { width, height: 900, deviceScaleFactor: 1, mobile: false });
			await Bun.sleep(400);
			const height = Math.min(await js('document.documentElement.scrollHeight'), 6000);
			await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
			await Bun.sleep(300);
			await Bun.write(path, Buffer.from((await send('Page.captureScreenshot')).data, 'base64'));
			const overflow = await js('document.documentElement.scrollWidth - innerWidth');
			await send('Emulation.clearDeviceMetricsOverride');
			return overflow;
		},
		close() {
			ws.close();
			process_.kill();
			rmSync(dir, { recursive: true, force: true });
		}
	};
}
