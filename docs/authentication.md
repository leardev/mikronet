# Authentication (OIDC)

MikroNet has no user accounts of its own. Sign-in goes through an OpenID Connect provider you
already run, such as Authentik or Keycloak, and your provider's groups decide who is an admin or a
viewer.

## While sign-in is off

A fresh installation starts with sign-in off (shown as "Bootstrap mode" in the settings). Then:

- everyone who can open MikroNet is an **administrator** and can change settings, add devices and
  export backups;
- requests that another website makes from a visitor's browser are refused, so a malicious page
  can't change your settings through your browser;
- [settings backups](backup-and-export.md) leave out passwords and secrets unless you opt in;
- changing the **sign-in settings** needs the [setup code](#the-setup-code) from the server log, so that
  nobody else on the network can connect their own provider and take MikroNet over.

Keep MikroNet on a trusted network until sign-in is on.

### The setup code

It proves that you have access to the server. MikroNet writes it to the backend's log when it starts,
and again when you try to save without it:

```bash
docker compose logs backend | grep "Setup code"     # or: docker logs mikronet-backend 2>&1 | grep "Setup code"
```

Use the last one: it changes with every start. Importing a [backup](backup-and-export.md) that changes
the sign-in settings asks for it too. Once sign-in is on, no code is needed.

## Roles

| Role | Can |
|---|---|
| **Admin** | Everything: settings, devices, integrations, alert rules, backups. Admins are viewers too |
| **Viewer** | See every page; change nothing |

A user who signs in but is in neither group gets no access.

## 1. Register MikroNet with your provider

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

### Authentik

1. Create an **OAuth2/OpenID Provider**: client type *Public*, redirect URIs as above.
2. Create an **Application** for it. Its slug is part of the authority.
3. Authority URL: `https://auth.example.com/application/o/<slug>/`, with the trailing slash, exactly
   as the provider page shows the issuer.
4. Authentik puts the user's groups into the `groups` claim through the `profile` scope. Use your
   Authentik group names as admin and viewer groups.

### Keycloak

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

## 2. Turn on sign-in in MikroNet

Go to **Settings → Authentication → OIDC Authentication**:

| Field | Example |
|---|---|
| **Authority URL** | `https://auth.example.com/application/o/mikronet/` |
| **Client ID** | The client ID from your provider |
| **Groups Claim** | `groups` |
| **Admin Groups** | `network-admins, infra-team` (comma-separated) |
| **Viewer Groups** | `network-viewers, all-staff` |

Turn on **Enabled**, enter the [setup code](#the-setup-code) and save. MikroNet refuses to turn sign-in on without an authority and a client
ID, because nobody could sign in. Reload the page: you are sent to your provider to sign in.

Test it in a private window with an admin and a viewer account before you close your current
session. Sessions renew themselves with the refresh token until your provider ends them.

## Locked out?

If a wrong setting keeps everyone out, turn sign-in off in the database and fix the settings in
the UI:

```bash
docker compose exec -T postgres psql -U postgres -d mikrotik_network \
  -c "UPDATE \"AppSettings\" SET \"Value\" = 'false' WHERE \"Key\" = 'oidc.enabled';"
```

(Replace `postgres` and `mikrotik_network` if you changed `POSTGRES_USER` or `POSTGRES_DB`.)
MikroNet is then open to everyone again until you turn sign-in back on.
