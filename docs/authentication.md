# Authentication

People sign in to MikroNet in one of two ways, and you can use both at once:

- **[Users](#users)** that you create in MikroNet, with a password and, if they like, a
  [passkey](#passkeys);
- **[Single sign-on](#single-sign-on-oidc)** through an OpenID Connect provider you already run, such as
  Authentik or Keycloak, whose groups decide who is an admin or a viewer.

Scripts, AI assistants and other systems use [API keys](#api-keys) instead.

## While sign-in is off

A fresh installation starts with sign-in off: there are no users and single sign-on is off. Then:

- everyone who can open MikroNet is an **administrator** and can change settings, add devices and
  export backups;
- requests that another website makes from a visitor's browser are refused, so a malicious page
  can't change your settings through your browser;
- [settings backups](backup-and-export.md) leave out passwords, secrets and users unless you opt in;
- API keys can't be created, so nobody can keep access after sign-in is turned on;
- adding the first user or changing the **sign-in settings** needs the [setup code](#the-setup-code) from
  the server log, so that nobody else on the network can create an account or connect their own provider
  and take MikroNet over.

Keep MikroNet on a trusted network until sign-in is on.

### The setup code

It proves that you have access to the server. MikroNet writes it to the backend's log when it starts,
and again when you try to save without it:

```bash
docker compose logs backend | grep "Setup code"     # or: docker logs mikronet-backend 2>&1 | grep "Setup code"
```

Use the last one: it changes with every start. Importing a [backup](backup-and-export.md) that changes
the sign-in settings or has users asks for it too. Once sign-in is on, no code is needed.

## Roles

| Role | Can |
|---|---|
| **Admin** | Everything: settings, devices, integrations, alert rules, backups. Admins are viewers too |
| **Viewer** | See every page; change nothing |

A user who signs in through single sign-on but is in neither group gets no access.

## Users

Under **Settings → Authentication → Users**, **Add user** creates an account with a user name, a
password (at least 8 characters) and a role. The first user turns sign-in on for everyone, needs the
[setup code](#the-setup-code) and must be an admin; you are signed in as that user right away.

- MikroNet always keeps at least one enabled admin. It refuses to delete, disable or demote the last
  one, and refuses to delete the last user, which would turn sign-in off again. With single sign-on on,
  local admins are optional.
- Turning **Can sign in** off, or setting a new password for someone, signs them out everywhere.
- Users change their own password under **Your account** (click your name in the sidebar). That signs
  them out on their other devices.
- After 5 wrong passwords for one user name from one address, or 20 from one address (an IPv6 /64 counts
  as one), MikroNet refuses sign-ins from there for 15 minutes. After 30 wrong passwords for one user name
  from anywhere, it refuses that name for 15 minutes, except from addresses that signed in as that user
  in the last 30 days, so guessing from elsewhere can't lock the real user out.
- A session lasts 7 days; **Sign out** ends it.

Passwords are stored as Argon2id hashes. [Settings backups](backup-and-export.md#users-and-api-keys) include users and
their password hashes while sign-in is on.

## Passkeys

Under **Your account → Passkeys**, **Add passkey** saves a passkey on your phone, computer, security
key or password manager. On the sign-in screen, **Sign in with a passkey** then signs you in with your
fingerprint, face or device PIN, without a user name or password.

Browsers allow passkeys only on a secure connection and for a host name. Open MikroNet with `https://`
and its name, such as `https://mikronet.home.arpa`, not by its IP address (`http://localhost` works for
testing). A passkey works only at the address where you added it.

## API keys

Under **Settings → Authentication → API keys**, **Create API key** makes a key for a script, an AI
assistant or another system:

- **Role**: **Viewer** keys can read everything; **Admin** keys can also change settings and devices. No
  key can manage users, API keys or sign-in, so a leaked key can't create more access.
- **Expires after**: 1 hour to 90 days, or **No expiry**. Expired keys stop working and can be deleted. A
  key without expiry works until you revoke it or its user is disabled or deleted; give keys for AI
  assistants a lifetime. Only users signed in with a local account can make one: MikroNet can't tell when
  someone leaves the identity provider, so keys made through single sign-on always expire.
- A key made by a user is never worth more than that user's account now: when the user is made a viewer,
  their keys can only read; when the user is disabled or deleted, their keys stop working.

The key is shown once. Send it in the `Authorization` header:

```bash
curl -H "Authorization: Bearer mnk_…" https://mikronet.example/api/v1/dashboard
```

The API is described at `/openapi/v1.json`. **Revoke** ends a key at once. Only a hash of each key is stored.
Prometheus scrapes [`/metrics`](metrics.md) with a Viewer key.

## Single sign-on (OIDC)

### 1. Register MikroNet with your provider

Create an application (client) of the **public** type, with no client secret. MikroNet uses the
authorization code flow with PKCE. If MikroNet runs at `https://mikronet.example.com`:

| Setting | Value |
|---|---|
| Client type | Public (single-page application), no secret |
| Grant / flow | Authorization code with PKCE; refresh tokens allowed |
| Redirect URIs | `https://mikronet.example.com/` and `https://mikronet.example.com/silent-renew.html` |
| Post-logout redirect URI | `https://mikronet.example.com/` |
| Allowed web origin (CORS) | `https://mikronet.example.com` |
| Scopes MikroNet requests | `openid profile email groups offline_access` |

MikroNet must be served over HTTPS (see [Installation](installation.md#https-and-reverse-proxies)):
browsers allow PKCE only on `https://` and `localhost`.

The browser sends the provider's **access token** to the MikroNet API, which accepts it only when:

- it is signed with a key from the provider's JWKS (found through
  `<authority>/.well-known/openid-configuration`);
- its `iss` (issuer) is exactly the **Authority URL** you enter, trailing slash included;
- its `aud` (audience) contains the **Client ID**;
- it hasn't expired (5 minutes of clock skew are allowed).

Roles come from the token's groups claim (`groups` by default), matched against your group lists
without regard to case. A `role` or `roles` claim, or Microsoft's
`http://schemas.microsoft.com/ws/2008/06/identity/claims/role`, that contains `admin` or `viewer`
(lower case, exact) works too.

#### Authentik

1. Create an **OAuth2/OpenID Provider**: client type *Public*, redirect URIs as above.
2. Create an **Application** for it. Its slug is part of the authority.
3. Authority URL: `https://auth.example.com/application/o/<slug>/`, with the trailing slash, exactly
   as the provider page shows the issuer.
4. Authentik puts the user's groups into the `groups` claim through the `profile` scope. Use your
   Authentik group names as admin and viewer groups.

#### Keycloak

1. Create a client with **Client authentication** off and **Standard flow** on, and enter the
   redirect URIs and web origin.
2. Authority URL: `https://keycloak.example.com/realms/<realm>`.
3. Keycloak's access tokens are issued for the audience `account` by default. Add an **Audience**
   mapper to the client's dedicated scope that adds the client ID to the access token.
4. Add a **Group Membership** mapper with the claim name `groups`, *Full group path* off and
   *Add to access token* on.
5. If Keycloak rejects the `groups` scope, create an optional client scope named `groups` and
   assign it to the client.

Other providers work as long as their access tokens meet the conditions above.

### 2. Turn on single sign-on in MikroNet

Go to **Settings → Authentication → Single sign-on (OIDC)**:

| Field | Example |
|---|---|
| **Authority URL** | `https://auth.example.com/application/o/mikronet/` |
| **Client ID** | The client ID from your provider |
| **Groups Claim** | `groups` |
| **Admin Groups** | `network-admins, infra-team` (comma-separated) |
| **Viewer Groups** | `network-viewers, all-staff` |

Turn on **Enabled**, enter the [setup code](#the-setup-code) and save. MikroNet refuses to turn sign-in on without an authority and a client
ID, because nobody could sign in. Reload the page: the sign-in screen offers your provider.

Test it in a private window with an admin and a viewer account before you close your current
session. Sessions renew themselves with the refresh token until your provider ends them.

## Locked out?

If a wrong setting or a forgotten password keeps everyone out, turn sign-in off in the database and
fix it in the UI. This turns single sign-on off and deletes all users with their passkeys, sessions and
API keys:

```bash
docker compose exec -T postgres psql -U postgres -d mikrotik_network \
  -c "UPDATE \"AppSettings\" SET \"Value\" = 'false' WHERE \"Key\" = 'oidc.enabled';" \
  -c "DELETE FROM \"Users\";" \
  -c "DELETE FROM \"AuthTokens\";"
```

(Replace `postgres` and `mikrotik_network` if you changed `POSTGRES_USER` or `POSTGRES_DB`.)
MikroNet is then open to everyone again until you turn sign-in back on.
