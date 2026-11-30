START TRANSACTION;
CREATE INDEX "IX_TrafficEntries_Timestamp" ON "TrafficEntries" ("Timestamp");

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260526154141_AddTrafficEntryTimestampIndex', '11.0.0');

COMMIT;

