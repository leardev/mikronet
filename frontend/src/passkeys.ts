/**
 * Passkeys in the browser: turns the server's options (base64url strings) into what navigator.credentials
 * expects, and the authenticator's answer back into base64url for the server.
 */
import { api, type AddPasskeyDto, type PasskeySignInDto } from './api';

function fromB64u(s: string): Uint8Array<ArrayBuffer> {
  const b64 = s.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (s.length % 4)) % 4);
  return Uint8Array.from(atob(b64), c => c.charCodeAt(0));
}

function toB64u(buf: ArrayBuffer): string {
  let s = '';
  for (const b of new Uint8Array(buf)) s += String.fromCharCode(b);
  return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

export function passkeysSupported(): boolean {
  return typeof window.PublicKeyCredential === 'function' && !!navigator.credentials;
}

/** The browser's reasons, as sentences that say what to do. */
function explain(e: unknown): Error {
  const name = e instanceof DOMException ? e.name : '';
  if (name === 'NotAllowedError' || name === 'AbortError') return new Error('The passkey prompt was closed or timed out. Try again.');
  if (name === 'InvalidStateError') return new Error('This passkey is already added to your account.');
  if (name === 'SecurityError') return new Error("This browser won't use passkeys on this address. Open MikroNet with https:// and its host name.");
  return e instanceof Error ? e : new Error(String(e));
}

type Descriptor = { type: 'public-key'; id: string };

/** Asks the browser for any passkey of this site, and signs in with it. Returns the session token. */
export async function signInWithPasskey(): Promise<string> {
  const { challengeId, publicKey: o } = await api.passkeySignInOptions();
  let credential: PublicKeyCredential;
  try {
    credential = await navigator.credentials.get({
      publicKey: {
        challenge: fromB64u(o.challenge as string),
        rpId: o.rpId as string,
        timeout: o.timeout as number,
        userVerification: 'required',
      },
    }) as PublicKeyCredential;
  } catch (e) {
    throw explain(e);
  }
  const r = credential.response as AuthenticatorAssertionResponse;
  const dto: PasskeySignInDto = {
    challengeId,
    credentialId: toB64u(credential.rawId),
    clientDataJson: toB64u(r.clientDataJSON),
    authenticatorData: toB64u(r.authenticatorData),
    signature: toB64u(r.signature),
    userHandle: r.userHandle ? toB64u(r.userHandle) : null,
  };
  return (await api.passkeySignIn(dto)).token;
}

/** Creates a passkey for the signed-in user and adds it to the account; their password confirms it's them. */
export async function addPasskey(name: string, currentPassword: string): Promise<void> {
  const { challengeId, publicKey: o } = await api.passkeyRegisterOptions(currentPassword);
  const rp = o.rp as { id: string; name: string };
  const user = o.user as { id: string; name: string; displayName: string };
  let credential: PublicKeyCredential;
  try {
    credential = await navigator.credentials.create({
      publicKey: {
        challenge: fromB64u(o.challenge as string),
        rp,
        user: { ...user, id: fromB64u(user.id) },
        pubKeyCredParams: o.pubKeyCredParams as PublicKeyCredentialParameters[],
        timeout: o.timeout as number,
        attestation: 'none',
        authenticatorSelection: { residentKey: 'required', requireResidentKey: true, userVerification: 'required' },
        excludeCredentials: (o.excludeCredentials as Descriptor[]).map(c => ({ type: c.type, id: fromB64u(c.id) })),
      },
    }) as PublicKeyCredential;
  } catch (e) {
    throw explain(e);
  }
  const r = credential.response as AuthenticatorAttestationResponse;
  const key = r.getPublicKey?.();
  if (!key) throw new Error("This browser can't add passkeys. Use a current version of Chrome, Edge, Firefox or Safari.");
  const dto: AddPasskeyDto = {
    challengeId,
    name,
    credentialId: toB64u(credential.rawId),
    clientDataJson: toB64u(r.clientDataJSON),
    authenticatorData: toB64u(r.getAuthenticatorData()),
    publicKey: toB64u(key),
    algorithm: r.getPublicKeyAlgorithm(),
  };
  await api.addPasskey(dto);
}
