export interface AuthStatusDto {
  authEnabled: boolean;
  authenticated: boolean;
  username: string | null;
  role: string;
  authority: string | null;
  clientId: string | null;
  oidcEnabled: boolean;
  /** Local accounts exist: sign-in with a password or passkey is offered */
  localSignIn: boolean;
  /** How the caller signed in */
  account: 'local' | 'oidc' | 'apiKey' | null;
}

export interface SessionDto {
  token: string;
  expiresAt: string;
}

/** Options for navigator.credentials; binary values are base64url */
export interface PasskeyOptionsDto {
  challengeId: string;
  // The WebAuthn options object as the server sends it; converted field by field in passkeys.ts
  publicKey: Record<string, unknown>;
}

export interface PasskeySignInDto {
  challengeId: string;
  credentialId: string;
  clientDataJson: string;
  authenticatorData: string;
  signature: string;
  userHandle: string | null;
}

export interface AddPasskeyDto {
  challengeId: string;
  name: string;
  credentialId: string;
  clientDataJson: string;
  authenticatorData: string;
  publicKey: string;
  algorithm: number;
}

export interface PasskeyDto {
  id: string;
  name: string;
  /** The host name the passkey works on */
  host: string;
  createdAt: string;
  lastUsedAt: string | null;
}

export type AccountRole = 'admin' | 'viewer';

export interface UserDto {
  id: string;
  username: string;
  role: AccountRole;
  enabled: boolean;
  createdAt: string;
  lastSignInAt: string | null;
  passkeyCount: number;
}

export interface CreateUserDto {
  username: string;
  password: string;
  role: AccountRole;
  setupCode?: string;
}

export interface UpdateUserDto {
  username?: string;
  role?: AccountRole;
  enabled?: boolean;
  password?: string;
}

export interface ApiKeyDto {
  id: string;
  name: string;
  role: AccountRole;
  createdBy: string | null;
  createdAt: string;
  /** null: works until revoked */
  expiresAt: string | null;
  lastUsedAt: string | null;
}

export interface CreateApiKeyDto {
  name: string;
  role: AccountRole;
  /** null: no expiry (only for keys made by a local account) */
  expiresInHours: number | null;
}

export interface CreatedApiKeyDto {
  apiKey: ApiKeyDto;
  /** Shown only once */
  token: string;
}

export interface OidcFrontendConfigDto {
  enabled: boolean;
  authority: string | null;
  clientId: string | null;
}

export interface OidcConfigDto {
  enabled: boolean;
  authority: string | null;
  clientId: string | null;
  adminGroups: string | null;
  viewerGroups: string | null;
  groupsClaim: string;
  /** Sign-in is off: changes need the setup code from the server log */
  setupCodeRequired: boolean;
}

export interface OidcConfigUpdateDto {
  enabled?: boolean;
  authority?: string;
  clientId?: string;
  adminGroups?: string;
  viewerGroups?: string;
  groupsClaim?: string;
  setupCode?: string;
}
