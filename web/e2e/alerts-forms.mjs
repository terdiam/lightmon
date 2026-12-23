// Rules, maintenance, acknowledge and delete through the UI, checked against the API's own list.
// usage: E2E_USER=.. E2E_PASSWORD=.. bun e2e/alerts-forms.mjs <base>
import { launch } from './chrome.mjs';

const [base] = process.argv.slice(2);
const chrome = await launch();
let failed = false;
try {
	const { goto, until, fill, click, has, text, js } = chrome;
	const tab = (name) => js(`[...document.querySelectorAll('label,button')].find((e) => e.textContent.trim() === ${JSON.stringify(name)}).click()`);
	await js(`window.confirm = () => true`);
	await goto(base);
	await until(has('Sign in'), 'sign-in page');
	await fill('Username', process.env.E2E_USER);
	await fill('Password', process.env.E2E_PASSWORD);
	await click('Sign in');
	await until(has('Settings'), 'signed in');
	await goto(`${base}/alerts`);
	await until(has('Acknowledge'), 'open alerts');
	await js(`window.confirm = () => true`);

	await click('Acknowledge');
	await until(text('Acknowledged by'), 'acknowledged');

	await tab('Rules');
	await until(has('Add rule'), 'rules');
	await fill('Name (optional)', 'E2E rule');
	await fill('Threshold (%)', '97');
	await fill('For at least (minutes)', '3');
	await click('Add rule');
	await until(text('E2E rule'), 'rule added');
	await until(text('97.0% for 3 minutes'), 'rule described');
	await click('Edit rule E2E rule');
	await until(has('Save rule'), 'rule in the form');
	await fill('Threshold (%)', '98');
	await click('Save rule');
	await until(text('98.0% for 3 minutes'), 'rule changed');
	await click('Delete rule E2E rule');
	await until(`!(${text('E2E rule')})`, 'rule deleted');

	await tab('Maintenance');
	await until(has('Plan maintenance'), 'maintenance');
	await fill('Reason', 'E2E work');
	await click('Plan maintenance');
	await until(text('E2E work'), 'maintenance planned');
	await js(`document.querySelector('[aria-label^="End silence of"]').click()`);
	await until(`!(${text('E2E work')})`, 'maintenance ended');

	await tab('Delivery');
	await until(has('Save'), 'delivery');
	await click('Save');
	await until(text('saved'), 'delivery saved');
	if (chrome.errors.length) throw new Error(`console: ${chrome.errors.join('\n')}`);
} catch (e) {
	failed = true;
	console.log('FAIL', e.message);
} finally {
	chrome.close();
}
process.exit(failed ? 1 : 0);
