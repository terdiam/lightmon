// Adds checks through the UI and waits for what a real agent answers.
// The host needs a web server on the port given, and the lightmon server on 8080.
// usage: E2E_USER=.. E2E_PASSWORD=.. bun e2e/checks.mjs <base> <port of a web server>
import { launch } from './chrome.mjs';

const [base, port] = process.argv.slice(2);
const chrome = await launch();
let failed = false;
try {
	const { goto, until, fill, click, has, text, js } = chrome;
	/** The row of a check says this. */
	const row = (name, ...words) =>
		`[...document.querySelectorAll('tbody tr')].some((r) => ${JSON.stringify([name, ...words])}.every((w) => r.innerText.includes(w)))`;
	const submit = () => js(`document.querySelector('dialog [type=submit]').click()`);
	const add = async (kind, address, name) => {
		await click('Add check');
		await until(`!!document.querySelector('dialog[open]')`, `form for ${name}`);
		await js(`document.querySelector('dialog input[value=${kind}]').click()`);
		await fill('Address', address);
		await fill('Name', name);
		await submit();
	};
	const added = (name) => until(`!document.querySelector('dialog') && ${row(name)}`, `${name} saved`);

	await goto(base);
	await until(has('Sign in'), 'sign-in page');
	await fill('Username', process.env.E2E_USER);
	await fill('Password', process.env.E2E_PASSWORD);
	await click('Sign in');
	await until(has('Settings'), 'signed in');
	await goto(`${base}/checks`);
	await until(has('Add check'), 'checks page');

	// The browser stops the first; the server the second.
	await add('tcp', 'no-port', 'E2E refused');
	await until(`!document.querySelector('dialog input[placeholder]').validity.valid`, 'no port: refused by the form');
	await fill('Address', 'a_b:70000');
	await submit();
	await until(text('Not an address for this type of check'), 'port 70000: refused by the server');
	await js(`[...document.querySelectorAll('dialog button')].find((b) => b.textContent.trim() === 'Cancel').click()`);
	await until(`!document.querySelector('dialog')`, 'form closed');

	for (const [kind, address, name] of [
		['http', `http://127.0.0.1:${port}/`, 'E2E web'],
		['http', `http://127.0.0.1:${port}/missing`, 'E2E not found'],
		['http', 'https://example.com/', 'E2E https'],
		['tcp', '127.0.0.1:8080', 'E2E port'],
		['tcp', '127.0.0.1:1', 'E2E closed'],
		['ping', '127.0.0.1', 'E2E ping'],
		['ping', '192.0.2.1', 'E2E silent']
	]) {
		await add(kind, address, name);
		await added(name);
		// With several hosts, the rows soon fill more than one page.
		await js(`(() => { const rows = [...document.querySelectorAll('select')].find((s) => s.value === '10'); if (rows) { rows.value = '50'; rows.dispatchEvent(new Event('change', { bubbles: true })); } })()`);
	}
	await until(row('E2E web', 'Answers', 'answered 200'), 'web server answers', 45);
	await until(row('E2E not found', 'Failing', 'answered 404'), 'a 404 is a failure', 45);
	await until(row('E2E https', 'Answers', 'days left'), 'certificate is read', 45);
	await until(row('E2E port', 'Answers', 'connected'), 'open port', 45);
	await until(row('E2E closed', 'Failing', 'refused'), 'closed port', 45);
	await until(row('E2E ping', 'Answers', '0.0%'), 'ping answers', 45);
	await until(row('E2E silent', 'Failing', '100.0%'), 'ping without an answer', 45);

	await click('Edit check E2E silent');
	await until(`!!document.querySelector('dialog[open]')`, 'check in the form');
	await fill('Name', 'E2E changed');
	await submit();
	await added('E2E changed');
	await js(`window.confirm = () => true`);
	await click('Delete check E2E changed');
	await until(`!(${row('E2E changed')})`, 'check deleted');
	if (chrome.errors.length) throw new Error(`console: ${chrome.errors.join('\n')}`);
} catch (e) {
	failed = true;
	console.log('FAIL', e.message);
} finally {
	chrome.close();
}
process.exit(failed ? 1 : 0);
