import { ApiError, api } from './api.js';

export const session = $state({ user: null, ready: false });

/** api() that returns to the sign-in form when the session has ended. */
export async function call(op, params) {
	try {
		return await api(op, params);
	} catch (error) {
		if (error instanceof ApiError && error.status === 401 && op !== 'login') session.user = null;
		throw error;
	}
}

export const isAdmin = () => session.user?.role === 'admin';
