START TRANSACTION;
ALTER TABLE "Devices" ADD "PollingIntervalSeconds" integer NOT NULL DEFAULT 5;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260515114119_AddDevicePollingInterval', '11.0.0');

COMMIT;

