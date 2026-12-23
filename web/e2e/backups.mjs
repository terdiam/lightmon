// Makes a backup key, turns backups on and makes one, all through the UI.
// usage: E2E_USER=.. E2E_PASSWORD=.. [S3_SECRET=..] bun e2e/backups.mjs <base> <key file to write> [<s3 address> <bucket> <access key>]
import { writeFileSync } from 'node:fs';
import { launch } from './chrome.mjs';

const [base, keyFile, s3, bucket, access] = process.argv.slice(2);
const chrome = await launch();
let failed = false;
try {
	const { goto, until, fill, click, has, text, js } = chrome;
	const check = (label) => js(`[...document.querySelectorAll('label')].find((l) => l.textContent.trim() === ${JSON.stringify(label)}).querySelector('input').click()`);
	await goto(base);
	await until(has('Sign in'), 'sign-in page');
	await fill('Username', process.env.E2E_USER);
	await fill('Password', process.env.E2E_PASSWORD);
	await click('Sign in');
	await until(has('Settings'), 'signed in');
	await goto(`${base}/settings`);
	await until(has('Create backup key'), 'no key yet');
	await click('Create backup key');
	await until(text('Save this key now'), 'key shown once');
	// What the download link holds, byte for byte.
	const data = await js(`document.querySelector('a[download]').href`);
	writeFileSync(keyFile, decodeURIComponent(data.split(',')[1]), { mode: 0o600 });
	await check('I have saved the key');
	await until(`![...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Hide key').disabled`, 'can hide the key');
	await click('Hide key');
	await until(`!(${text('AGE-SECRET-KEY')})`, 'key gone');
	await check('Back up every day');
	if (s3) {
		await check('Send to S3 storage');
		await until(text('Bucket'), 'S3 form');
		await fill('Address', s3);
		await fill('Bucket', bucket);
		await fill('Access key', access);
		await fill('Secret key', process.env.S3_SECRET);
	}
	await click('Save backups');
	await until(text('Backups saved.'), 'saved');
	await click('Back up now');
	await until(`document.querySelector('td') && ${text('Done')}`, 'backup done', 60);
	if (s3) await until(text('This server and S3'), 'stored in both places');
	if (chrome.errors.length) throw new Error(`console: ${chrome.errors.join('\n')}`);
} catch (e) {
	failed = true;
	console.log('FAIL', e.message);
} finally {
	chrome.close();
}
process.exit(failed ? 1 : 0);
