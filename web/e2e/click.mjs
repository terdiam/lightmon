// Signs in, opens a page, presses one button and waits for a text.
// usage: E2E_USER=.. E2E_PASSWORD=.. bun e2e/click.mjs <url> <button> <text>
import { launch } from './chrome.mjs';

const [url, button, expected] = process.argv.slice(2);
const chrome = await launch();
let failed = false;
try {
	const { goto, until, fill, click, has, text } = chrome;
	await goto(new URL(url).origin);
	await until(has('Sign in'), 'sign-in page');
	await fill('Username', process.env.E2E_USER);
	await fill('Password', process.env.E2E_PASSWORD);
	await click('Sign in');
	await until(has('Settings'), 'signed in');
	await goto(url);
	await until(has(button), button);
	await click(button);
	await until(text(expected), expected, 60);
} catch (e) {
	failed = true;
	console.log('FAIL', e.message);
} finally {
	chrome.close();
}
process.exit(failed ? 1 : 0);
