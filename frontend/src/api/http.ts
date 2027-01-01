export const BASE = '/api/v1';
/** localStorage key of the session from a password or passkey sign-in */
export const SESSION_KEY = 'mikronet_session';

/** Returns auth headers if a token is available */
export function authHeaders(): Record<string, string> {
  const session = localStorage.getItem(SESSION_KEY);
  if (session) return { Authorization: `Bearer ${session}` };
  // Check for OIDC token in localStorage (oidc-client-ts stores it)
  // Or check test token
  const testToken = localStorage.getItem('test_jwt_token');
  if (testToken) return { Authorization: `Bearer ${testToken}` };

  // Look for oidc-client-ts stored user
  for (let i = 0; i < localStorage.length; i++) {
    const key = localStorage.key(i);
    if (key && key.startsWith('oidc.user:')) {
      try {
        const data = JSON.parse(localStorage.getItem(key)!);
        if (data?.access_token) return { Authorization: `Bearer ${data.access_token}` };
      } catch { /* ignore */ }
    }
  }
  return {};
}

/** For responses that don't explain themselves. */
function statusMessage(status: number): string {
  if (status === 401) return 'Your session has expired. Sign in again.';
  if (status === 403) return "You don't have permission to do this.";
  if (status === 404) return 'Not found. It may have been deleted.';
  if (status === 413) return 'The file is too large for the server, or for a proxy in front of it.';
  if (status === 502 || status === 503 || status === 504) return "The server isn't available right now. Try again in a moment.";
  if (status >= 500) return 'Something went wrong on the server. Try again, or check its logs.';
  return `The request failed (HTTP ${status}).`;
}

async function extractError(res: Response): Promise<{ message: string; field?: string; code?: string }> {
  const fallback = statusMessage(res.status);
  const text = (await res.text().catch(() => '')).trim();
  // The backend sends simple messages as plain text; a proxy's own error page is HTML
  if (text && res.headers.get('Content-Type')?.startsWith('text/plain')) return { message: text };
  try {
    const data = JSON.parse(text);
    const field = data && typeof data.field === 'string' ? data.field : undefined;
    const code = data && typeof data.code === 'string' ? data.code : undefined;
    if (data && typeof data.error === 'string') return { message: data.error, field, code };
    if (data && typeof data.message === 'string') return { message: data.message, field, code };
    // RFC 7807 problem details; validation problems list their messages by field
    if (data && typeof data.errors === 'object' && data.errors) {
      const messages = Object.values(data.errors).flat().filter(m => typeof m === 'string');
      if (messages.length > 0) return { message: messages.join(' '), field, code };
    }
    if (data && typeof data.title === 'string') {
      if (typeof data.detail === 'string') return { message: `${data.title}: ${data.detail}`, field, code };
      // Without a detail, the titles of 404 and 5xx only name the status
      return { message: res.status === 404 || res.status >= 500 ? fallback : data.title, field, code };
    }
    if (code) return { message: code, code };
  } catch { /* body wasn't JSON */ }
  return { message: fallback };
}

/** Non-2xx API response; `status` lets callers tell client errors (no point retrying) from outages. */
export class ApiError extends Error {
  readonly status: number;
  /** The form field a validation error belongs to */
  readonly field?: string;
  /** Machine-readable error code (e.g. "fingerprint_changed") */
  readonly code?: string;
  constructor(message: string, status: number, field?: string, code?: string) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.field = field;
    this.code = code;
  }
}

/** The text to show for a caught error, without the class name `String(e)` puts in front. */
export function errorMessage(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** fetch() whose network failures read as a sentence instead of the browser's "Failed to fetch". */
async function send(url: string, init: RequestInit): Promise<Response> {
  try {
    return await fetch(url, init);
  } catch (cause) {
    throw new Error("Can't reach the server. Check your connection and try again.", { cause });
  }
}

const unauthorizedListeners = new Set<() => void>();

/** Subscribe to 401 responses from any API call (expired/invalid session). */
export function onUnauthorized(listener: () => void): () => void {
  unauthorizedListeners.add(listener);
  return () => { unauthorizedListeners.delete(listener); };
}

async function ensureOk(res: Response): Promise<void> {
  if (res.ok) return;
  if (res.status === 401) unauthorizedListeners.forEach(l => l());
  const e = await extractError(res);
  throw new ApiError(e.message, res.status, e.field, e.code);
}

/** Parses a JSON body, tolerating empty responses (e.g. 204 No Content). */
export async function parseJsonBody<T>(res: Response): Promise<T> {
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

export type QueryValue = string | number | boolean | null | undefined | readonly string[];

/**
 * `?a=1&b=x` from the given values, or '' when none are left. `undefined`, `null`, `''`, `false` and empty
 * lists are left out (`true` is sent as "true", lists are comma-joined); numbers are always sent, 0 included.
 */
export function qs(params: Record<string, QueryValue>): string {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v === undefined || v === null || v === '' || v === false) continue;
    if (Array.isArray(v)) {
      if (v.length > 0) p.set(k, v.join(','));
    } else {
      p.set(k, String(v));
    }
  }
  const text = p.toString();
  return text ? `?${text}` : '';
}

/** Sends a request to the API (JSON body when given) and throws {@link ApiError} for non-2xx responses. */
export async function request(method: 'GET' | 'POST' | 'PUT' | 'DELETE', url: string, body?: unknown): Promise<Response> {
  const headers = authHeaders();
  const init: RequestInit = { method, headers };
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    init.body = JSON.stringify(body);
  }
  const res = await send(`${BASE}${url}`, init);
  await ensureOk(res);
  return res;
}

export const fetchJson = async <T>(url: string): Promise<T> => parseJsonBody<T>(await request('GET', url));
export const postJson = async <T>(url: string, body: unknown): Promise<T> => parseJsonBody<T>(await request('POST', url, body));
export const putJson = async <T>(url: string, body: unknown): Promise<T> => parseJsonBody<T>(await request('PUT', url, body));
export const deleteReq = async (url: string): Promise<void> => { await request('DELETE', url); };

/** Strips any directory component so a server-supplied name can't escape the download folder. */
function sanitizeFilename(name: string): string {
  return name.replace(/[\\/]/g, '_').replace(/^\.+/, '').trim();
}

function filenameFor(res: Response, url: string): string {
  const disposition = res.headers.get('Content-Disposition');
  const match = disposition?.match(/filename\*?=(?:UTF-8'')?"?([^";]+)"?/i);
  if (match) {
    const decoded = sanitizeFilename(decodeURIComponent(match[1]));
    if (decoded) return decoded;
  }
  // .../export/traffic/json?hours=168 -> traffic.json
  const [path] = url.split('?');
  const parts = path.split('/').filter(Boolean);
  const format = parts.pop() ?? 'txt';
  const subject = parts.pop() ?? 'export';
  return `${subject}.${format}`;
}

/**
 * Downloads a file from an authenticated endpoint. A plain `<a href download>` cannot carry the
 * bearer token, so behind an auth proxy those links come back 401.
 */
export async function downloadFile(url: string): Promise<void> {
  const res = await send(url, { headers: authHeaders() });
  await ensureOk(res);

  const blob = await res.blob();
  const objectUrl = URL.createObjectURL(blob);
  try {
    const a = document.createElement('a');
    a.href = objectUrl;
    a.download = filenameFor(res, url);
    document.body.appendChild(a);
    a.click();
    a.remove();
  } finally {
    URL.revokeObjectURL(objectUrl);
  }
}
