import { UserManager } from 'oidc-client-ts';

// This page is loaded in a hidden iframe by oidc-client-ts to complete
// the silent token renewal flow. It must be registered as silent_redirect_uri
// in the UserManager configuration.
// Settings are not needed for the callback — the UserManager reads state from storage
new UserManager({ authority: '', client_id: '', redirect_uri: '' }).signinSilentCallback().catch(console.error);
