// Single sign-on against a real Keycloak in Docker.
// Needs `cargo build`, Docker, Chrome and DATABASE_URL (an empty TimescaleDB database).
import { randomBytes } from 'node:crypto';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { launch } from './chrome.mjs';

const root = join(import.meta.dir, '../..');
const dir = mkdtempSync(join(tmpdir(), 'lightmon-oidc-'));
const base = 'http://localhost:8098';
const issuer = 'http://localhost:8181/realms/ops';
const password = randomBytes(12).toString('hex');
const secret = randomBytes(16).toString('hex');
const person = (username, groups) => ({
	username, groups, enabled: true, email: `${username}@example.test`, emailVerified: true, firstName: username, lastName: 'Test',
	credentials: [{ type: 'password', value: password, temporary: false }]
});
await Bun.write(join(dir, 'realm.json'), JSON.stringify({
	realm: 'ops', enabled: true, sslRequired: 'none',
	groups: ['admins', 'staff', 'guests'].map((name) => ({ name })),
	users: [person('ana', ['admins']), person('budi', ['staff']), person('gita', ['guests']), person('local', ['staff'])],
	clients: [{
		clientId: 'lightmon', secret, protocol: 'openid-connect', publicClient: false, standardFlowEnabled: true,
		redirectUris: [`${base}/api/auth/oidc/callback`], attributes: { 'pkce.code.challenge.method': 'S256' },
		protocolMappers: [{
			name: 'groups', protocol: 'openid-connect', protocolMapper: 'oidc-group-membership-mapper',
			config: { 'claim.name': 'groups', 'full.path': 'false', 'id.token.claim': 'true' }
		}]
	}]
}));

const env = {
	...process.env, LIGHTMON_KEY_FILE: join(dir, 'server.key'), LIGHTMON_LISTEN: '127.0.0.1:8098', LIGHTMON_PUBLIC_URL: base,
	LIGHTMON_ADMIN_PASSWORD: password, LIGHTMON_OIDC_ISSUER: issuer, LIGHTMON_OIDC_CLIENT_ID: 'lightmon', LIGHTMON_OIDC_CLIENT_SECRET: secret,
	LIGHTMON_OIDC_NAME: 'Keycloak', LIGHTMON_OIDC_ADMIN: 'admins', LIGHTMON_OIDC_VIEWER: 'staff'
};
const bin = join(root, 'target/debug/lightmon-server');
const keycloak = 'lightmon-e2e-keycloak';
await Bun.$`docker run -d --rm --name ${keycloak} -p 127.0.0.1:8181:8080 -v ${dir}/realm.json:/opt/keycloak/data/import/realm.json:ro quay.io/keycloak/keycloak:latest start-dev --import-realm`.quiet();
let server, chrome, failed = false;
try {
	await Bun.spawn([bin, 'create-admin', 'local'], { env, stdout: 'ignore', stderr: 'ignore' }).exited;
	server = Bun.spawn([bin, 'serve'], { env, stdout: Bun.file(join(dir, 'server.log')), stderr: 'inherit' });
	for (let i = 0; ; i++) {
		if ((await fetch(`${issuer}/.well-known/openid-configuration`).catch(() => ({}))).ok) break;
		if (i > 120) throw new Error('Keycloak did not start');
		await Bun.sleep(500);
	}
	console.log('ok   Keycloak is up');
	chrome = await launch();
	const { goto, until, has, text, js, click, clearCookies, shot } = chrome;

	const signIn = async (who) => {
		await clearCookies();
		await goto(base);
		await until(has('Sign in with Keycloak'), `${who}: button offered`);
		await click('Sign in with Keycloak');
		await until(`location.port === '8181' && !!document.querySelector('#kc-login')`, `${who}: Keycloak sign-in page`);
		await js(`(() => { document.querySelector('#username').value = ${JSON.stringify(who)}; document.querySelector('#password').value = ${JSON.stringify(password)}; document.querySelector('#kc-login').click(); })()`);
		await until(`location.port === '8098' && document.readyState === 'complete'`, `${who}: back at lightmon`);
	};
	await signIn('ana');
	await until(`${has('Users')} && ${text('ana')}`, 'admin group becomes admin');
	await goto(`${base}/settings`);
	await until(text('You sign in through single sign-on'), 'settings explain single sign-on');
	await shot('/tmp/lightmon-sso.png');
	await signIn('budi');
	await until(`${has('Hosts')} && !${has('Users')} && ${text('budi')}`, 'staff group becomes viewer');
	await signIn('gita');
	await until(text('not allowed to use lightmon'), 'no matching group is refused');
	await signIn('local');
	await until(text('A local account already has your username'), 'local account is not taken over');
	if (chrome.errors.length) throw new Error(chrome.errors.join('\n'));
} catch (e) {
	failed = true;
	console.log('FAIL', e.message, '\n', await Bun.file(join(dir, 'server.log')).text().catch(() => ''));
} finally {
	chrome?.close();
	server?.kill();
	await Bun.$`docker stop -t 1 ${keycloak}`.quiet().nothrow();
	rmSync(dir, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
