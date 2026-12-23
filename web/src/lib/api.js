// Every API call is HPKE-sealed to the server key, inside TLS. See crates/protocol.
import { Aes256Gcm, CipherSuite, HkdfSha256 } from '@hpke/core';
import { DhkemX25519HkdfSha256 } from '@hpke/dhkem-x25519';

const suite = new CipherSuite({
	kem: new DhkemX25519HkdfSha256(),
	kdf: new HkdfSha256(),
	aead: new Aes256Gcm()
});
const encoder = new TextEncoder();
const HEADER = new Uint8Array([1, 1]); // version, key id

export class ApiError extends Error {
	constructor(status) {
		super(MESSAGES[status] ?? `Request failed (${status}).`);
		this.status = status;
	}
}

const MESSAGES = {
	401: 'Signed out. Sign in again.',
	403: 'You are not allowed to do that.',
	404: 'Not found.',
	409: 'That name is already taken.',
	422: 'The server rejected the values.'
};

let server; // { publicKey, offsetUs }

async function serverInfo() {
	if (server) return server;
	if (!crypto.subtle) throw new Error('Open this page over https:// (or on localhost).');
	const response = await fetch('/api/web/key');
	if (!response.ok) throw new ApiError(response.status);
	const { key, now_us } = await response.json();
	const raw = Uint8Array.from(key.match(/../g), (byte) => parseInt(byte, 16));
	server = {
		publicKey: await suite.kem.deserializePublicKey(raw),
		// The server rejects stale requests; follow its clock, not this one.
		offsetUs: now_us - Date.now() * 1000
	};
	return server;
}

export async function api(op, params = {}, retried = false) {
	const { publicKey, offsetUs } = await serverInfo();
	const sender = await suite.createSenderContext({
		recipientPublicKey: publicKey,
		info: encoder.encode('/api/web')
	});
	const request = { op, ...params, sent_at_us: Date.now() * 1000 + offsetUs };
	const sealed = await sender.seal(encoder.encode(JSON.stringify(request)), HEADER);
	const response = await fetch('/api/web', {
		method: 'POST',
		headers: { 'content-type': 'application/octet-stream' },
		body: new Blob([HEADER, sender.enc, sealed])
	});
	if (response.status === 400 && !retried) {
		server = undefined; // the server key or the clock may have changed
		return api(op, params, true);
	}
	if (!response.ok) throw new ApiError(response.status);

	const wire = new Uint8Array(await response.arrayBuffer());
	const secret = await sender.export(encoder.encode('lightmon response'), 32);
	const key = await crypto.subtle.importKey('raw', secret, 'AES-GCM', false, ['decrypt']);
	const plain = await crypto.subtle.decrypt(
		{ name: 'AES-GCM', iv: wire.subarray(0, 12) },
		key,
		wire.subarray(12)
	);
	return JSON.parse(new TextDecoder().decode(plain));
}
