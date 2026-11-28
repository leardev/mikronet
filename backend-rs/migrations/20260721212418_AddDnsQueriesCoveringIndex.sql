START TRANSACTION;
DROP INDEX "IX_DnsQueries_Timestamp_ClientIp";

DROP INDEX "IX_DnsQueries_Timestamp_Domain";

COMMIT;

CREATE INDEX CONCURRENTLY IF NOT EXISTS "IX_DnsQueries_Timestamp_Covering"
ON "DnsQueries" ("Timestamp")
INCLUDE ("ClientIp", "Domain");

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260721212418_AddDnsQueriesCoveringIndex', '11.0.0');

