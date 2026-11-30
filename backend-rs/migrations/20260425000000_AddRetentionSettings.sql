START TRANSACTION;
INSERT INTO "AppSettings" ("Key", "Value")
VALUES ('retention.deviceMetrics.days', '30');

INSERT INTO "AppSettings" ("Key", "Value")
VALUES ('retention.latency.days', '30');

INSERT INTO "AppSettings" ("Key", "Value")
VALUES ('retention.traffic.days', '14');

INSERT INTO "AppSettings" ("Key", "Value")
VALUES ('retention.geoTraffic.days', '30');

INSERT INTO "AppSettings" ("Key", "Value")
VALUES ('retention.arpEntries.days', '7');

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260425000000_AddRetentionSettings', '11.0.0');

COMMIT;

