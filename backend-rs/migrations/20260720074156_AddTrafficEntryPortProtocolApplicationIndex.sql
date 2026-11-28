CREATE INDEX CONCURRENTLY IF NOT EXISTS "IX_TrafficEntries_Port_Protocol_Application"
ON "TrafficEntries" ("Port", "Protocol", "Application")
WHERE "Port" IS NOT NULL;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260720074156_AddTrafficEntryPortProtocolApplicationIndex', '11.0.0');

