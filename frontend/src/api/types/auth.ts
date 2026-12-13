export interface AuthStatusDto {
  authEnabled: boolean;
  authenticated: boolean;
  username: string | null;
  role: string;
  authority: string | null;
  clientId: string | null;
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
