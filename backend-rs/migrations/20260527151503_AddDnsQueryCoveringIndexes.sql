START TRANSACTION;
CREATE INDEX "IX_DnsQueries_Timestamp_ClientIp" ON "DnsQueries" ("Timestamp", "ClientIp");

CREATE INDEX "IX_DnsQueries_Timestamp_Domain" ON "DnsQueries" ("Timestamp", "Domain");

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260527151503_AddDnsQueryCoveringIndexes', '11.0.0');

COMMIT;

