START TRANSACTION;
ALTER TABLE "Devices" ADD "LanInterfaceList" character varying(500);

ALTER TABLE "Devices" ADD "WanInterfaceList" character varying(500);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260428100000_AddDeviceInterfaceLists', '11.0.0');

COMMIT;

