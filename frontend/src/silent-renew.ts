import { UserManager } from 'oidc-client-ts';

// This page is loaded in a hidden iframe by oidc-client-ts to complete
// the silent token renewal flow. It must be registered as silent_redirect_uri
// in the UserManager configuration.
new UserManager({}).signinSilentCallback().catch(console.error);
