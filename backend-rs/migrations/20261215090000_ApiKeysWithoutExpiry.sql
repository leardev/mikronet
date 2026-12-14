-- API keys may be made without an expiry: they work until revoked. Sessions always expire.
START TRANSACTION;

ALTER TABLE "AuthTokens" ALTER COLUMN "ExpiresAt" DROP NOT NULL;
ALTER TABLE "AuthTokens" ADD CONSTRAINT "CK_AuthTokens_SessionExpires" CHECK ("Kind" <> 'session' OR "ExpiresAt" IS NOT NULL);

COMMIT;
