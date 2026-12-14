-- Local sign-in: user accounts with a password and passkeys, and bearer tokens for sessions and API keys.
-- While any user exists, sign-in is required even without an identity provider.
START TRANSACTION;

CREATE TABLE "Users" (
    "Id" uuid NOT NULL,
    "Username" character varying(64) NOT NULL,
    -- Argon2id PHC string
    "PasswordHash" text NOT NULL,
    "Role" character varying(16) NOT NULL,
    "Enabled" boolean NOT NULL DEFAULT true,
    "CreatedAt" timestamp with time zone NOT NULL,
    "LastSignInAt" timestamp with time zone,
    CONSTRAINT "PK_Users" PRIMARY KEY ("Id"),
    CONSTRAINT "CK_Users_Role" CHECK ("Role" IN ('admin', 'viewer'))
);
CREATE UNIQUE INDEX "IX_Users_Username" ON "Users" (lower("Username"));

CREATE TABLE "Passkeys" (
    "Id" uuid NOT NULL,
    "UserId" uuid NOT NULL,
    "Name" character varying(64) NOT NULL,
    "CredentialId" bytea NOT NULL,
    -- SubjectPublicKeyInfo (DER) and its COSE algorithm
    "PublicKey" bytea NOT NULL,
    "Algorithm" integer NOT NULL,
    -- The host name the passkey belongs to; a passkey works only there
    "RpId" character varying(253) NOT NULL,
    "SignCount" bigint NOT NULL DEFAULT 0,
    "CreatedAt" timestamp with time zone NOT NULL,
    "LastUsedAt" timestamp with time zone,
    CONSTRAINT "PK_Passkeys" PRIMARY KEY ("Id"),
    CONSTRAINT "FK_Passkeys_Users_UserId" FOREIGN KEY ("UserId") REFERENCES "Users" ("Id") ON DELETE CASCADE
);
CREATE UNIQUE INDEX "IX_Passkeys_CredentialId" ON "Passkeys" ("CredentialId");
CREATE INDEX "IX_Passkeys_UserId" ON "Passkeys" ("UserId");

-- Sessions belong to a user and take its role; API keys carry their own role. Only a SHA-256 of the
-- token is stored.
CREATE TABLE "AuthTokens" (
    "Id" uuid NOT NULL,
    "TokenHash" bytea NOT NULL,
    "Kind" character varying(16) NOT NULL,
    "UserId" uuid,
    "Name" character varying(64),
    "Role" character varying(16),
    "CreatedBy" character varying(100),
    -- The local admin who created an API key: the key is never worth more than that account is now
    "CreatedByUserId" uuid,
    "CreatedAt" timestamp with time zone NOT NULL,
    "ExpiresAt" timestamp with time zone NOT NULL,
    "LastUsedAt" timestamp with time zone,
    CONSTRAINT "PK_AuthTokens" PRIMARY KEY ("Id"),
    CONSTRAINT "FK_AuthTokens_Users_UserId" FOREIGN KEY ("UserId") REFERENCES "Users" ("Id") ON DELETE CASCADE,
    CONSTRAINT "FK_AuthTokens_Users_CreatedByUserId" FOREIGN KEY ("CreatedByUserId") REFERENCES "Users" ("Id") ON DELETE CASCADE,
    CONSTRAINT "CK_AuthTokens_Kind" CHECK (
        ("Kind" = 'session' AND "UserId" IS NOT NULL)
        OR ("Kind" = 'apikey' AND "UserId" IS NULL AND "Name" IS NOT NULL AND "Role" IN ('admin', 'viewer'))
    )
);
CREATE UNIQUE INDEX "IX_AuthTokens_TokenHash" ON "AuthTokens" ("TokenHash");
CREATE INDEX "IX_AuthTokens_UserId" ON "AuthTokens" ("UserId");
CREATE INDEX "IX_AuthTokens_CreatedByUserId" ON "AuthTokens" ("CreatedByUserId");

COMMIT;
