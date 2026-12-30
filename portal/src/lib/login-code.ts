/**
 * The one-time sign-in link of `sudo tapkvm-server admin login-code` (D50, D188): https://host/#login-code=…
 * main.ts imports this file before the router, so the code leaves the address bar and the history at once.
 */
const found = /^#login-code=([A-Za-z0-9_-]{16,64})$/.exec(location.hash)
if (found) history.replaceState(null, '', location.pathname)
export const loginCode = found?.[1] ?? ''
