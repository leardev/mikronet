START TRANSACTION;
ALTER TABLE "TrafficEntries" ADD "IsRouterOriginated" boolean NOT NULL DEFAULT FALSE;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260509000000_AddTrafficRouterOriginatedFlag', '11.0.0');

COMMIT;

