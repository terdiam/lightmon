// WebAuthn in the browser, with the JSON forms the server speaks.

/** False where the browser lacks passkeys or the JSON helpers; hide the buttons then. */
export const passkeysSupported = () =>
	typeof PublicKeyCredential === 'function' && typeof PublicKeyCredential.parseCreationOptionsFromJSON === 'function';

export async function createPasskey(options) {
	const publicKey = PublicKeyCredential.parseCreationOptionsFromJSON(options.publicKey);
	return (await navigator.credentials.create({ publicKey })).toJSON();
}

export async function getPasskey(options) {
	const publicKey = PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey);
	return (await navigator.credentials.get({ publicKey })).toJSON();
}

/** A readable reason for a failed or cancelled prompt. */
export function passkeyError(error) {
	if (error.name === 'NotAllowedError') return 'The passkey request was cancelled or timed out.';
	if (error.name === 'InvalidStateError') return 'This device already has a passkey for your account.';
	if (error.name === 'SecurityError') return 'Passkeys are set up for a different address than this one.';
	return error.message;
}
