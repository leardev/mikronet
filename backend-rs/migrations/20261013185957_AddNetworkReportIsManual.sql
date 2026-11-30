START TRANSACTION;
ALTER TABLE "NetworkReports" ADD "IsManual" boolean NOT NULL DEFAULT FALSE;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261013185957_AddNetworkReportIsManual', '11.0.0');

COMMIT;

