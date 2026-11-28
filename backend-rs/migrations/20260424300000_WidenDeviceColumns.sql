START TRANSACTION;
ALTER TABLE "Devices" ALTER COLUMN "Host" TYPE character varying(255);

ALTER TABLE "Devices" ALTER COLUMN "EncryptedPassword" TYPE character varying(2000);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260424300000_WidenDeviceColumns', '11.0.0');

COMMIT;

