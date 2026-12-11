-- A UniFi console with a self-signed certificate is trusted by pinning the certificate's SHA-256
-- fingerprint (lowercase hex) instead of skipping verification. NULL until the first connection pins it.
START TRANSACTION;

ALTER TABLE "UnifiConfigs" ADD COLUMN "TlsFingerprint" character varying(64);

COMMIT;
