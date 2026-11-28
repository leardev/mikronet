START TRANSACTION;
DROP INDEX "IX_TrafficEntries_Timestamp_Application";

DROP INDEX "IX_TrafficEntries_Timestamp_DestinationCountry";

COMMIT;

CREATE INDEX CONCURRENTLY IF NOT EXISTS "IX_TrafficEntries_Timestamp_Covering"
ON "TrafficEntries" ("Timestamp")
INCLUDE ("DeviceId", "Application", "Protocol", "Port", "TxBytes", "RxBytes", "SourceIp", "SourceMac", "DestinationIp", "DestinationDomain", "DestinationAsn", "DestinationCountry")
WHERE "IsRouterOriginated" = false;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260721210952_AddTrafficEntryCoveringIndex', '11.0.0');

