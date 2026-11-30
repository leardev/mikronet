START TRANSACTION;
CREATE INDEX "IX_TrafficEntries_Timestamp_Application" ON "TrafficEntries" ("Timestamp", "Application") WHERE "IsRouterOriginated" = false;

CREATE INDEX "IX_TrafficEntries_Timestamp_DestinationCountry" ON "TrafficEntries" ("Timestamp", "DestinationCountry") WHERE "IsRouterOriginated" = false;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260527152451_AddTrafficEntryPartialIndexes', '11.0.0');

COMMIT;

