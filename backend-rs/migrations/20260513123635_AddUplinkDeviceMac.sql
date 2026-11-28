START TRANSACTION;
ALTER TABLE "UnifiDevices" ADD "UnifiDeviceId" character varying(50);

ALTER TABLE "Clients" ADD "UplinkDeviceMac" character varying(50);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260513123635_AddUplinkDeviceMac', '11.0.0');

COMMIT;

