START TRANSACTION;
CREATE TABLE "AppSettings" (
    "Key" character varying(100) NOT NULL,
    "Value" character varying(500) NOT NULL,
    CONSTRAINT "PK_AppSettings" PRIMARY KEY ("Key")
);

INSERT INTO "AppSettings" ("Key", "Value")
VALUES ('traffic.dnsEnrichment', 'true');

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260424200000_AddAppSettings', '11.0.0');

COMMIT;

