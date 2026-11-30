START TRANSACTION;
UPDATE "Devices"
SET "DeviceType" = 'RouterOsSwitch'
WHERE "DeviceType" IN ('SwitchOsSwitch', 'SwitchOsLite');

UPDATE "UnifiDevices"
SET "DeviceType" = 'RouterOsSwitch'
WHERE "DeviceType" IN ('SwitchOsSwitch', 'SwitchOsLite');

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260428000000_RemoveSwitchOs', '11.0.0');

COMMIT;

