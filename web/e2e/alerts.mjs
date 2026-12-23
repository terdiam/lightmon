// Adds an email channel in the UI and sends a test through a real mail server (Mailpit).
// usage: E2E_USER=.. E2E_PASSWORD=.. bun e2e/alerts.mjs <base> <smtp port> <mailpit http>
import { launch } from './chrome.mjs';

const [base, port, mailpit] = process.argv.slice(2);
const chrome = await launch();
let failed = false;
const choose = (label, value) =>
	chrome.js(`(() => {
		const label = [...document.querySelectorAll('label')].filter((l) => l.textContent.trim().startsWith(${JSON.stringify(label)})).at(-1);
		const select = document.getElementById(label.htmlFor) ?? label.querySelector('select');
		select.value = ${JSON.stringify(value)};
		select.dispatchEvent(new Event('change', { bubbles: true }));
	})()`);
try {
	const { goto, until, fill, click, has, text } = chrome;
	await goto(base);
	await until(has('Sign in'), 'sign-in page');
	await fill('Username', process.env.E2E_USER);
	await fill('Password', process.env.E2E_PASSWORD);
	await click('Sign in');
	await until(has('Settings'), 'signed in');
	await goto(`${base}/alerts`);
	await until(has('Channels'), 'alerts page');
	await click('Channels');
	await until(has('Add channel'), 'channels tab');
	await choose('Kind', 'email');
	await until(text('Mail server'), 'email form');
	await fill('Mail server', '127.0.0.1');
	await fill('Port', port);
	await choose('Encryption', 'none');
	await fill('From', 'lightmon@example.com');
	await fill('To', 'ops@example.com, night@example.com');
	await click('Add channel');
	await until(text('Channel saved.'), 'channel saved');
	await click('Send test');
	await until(text('Test message sent.'), 'test sent');
	const { messages } = await (await fetch(`${mailpit}/api/v1/messages`)).json();
	const mail = messages.find((m) => m.Subject.includes('Test message'));
	if (mail?.To.length !== 2) throw new Error('the mail server did not get it');
	console.log('ok   mail server got the test for both recipients');
	if (chrome.errors.length) throw new Error(`console: ${chrome.errors.join('\n')}`);
} catch (e) {
	failed = true;
	console.log('FAIL', e.message);
} finally {
	chrome.close();
}
process.exit(failed ? 1 : 0);
