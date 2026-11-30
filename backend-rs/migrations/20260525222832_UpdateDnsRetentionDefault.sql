START TRANSACTION;
UPDATE "AppSettings" SET "Value" = '30'
WHERE "Key" = 'retention.dnsQueries.days';

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260525222832_UpdateDnsRetentionDefault', '11.0.0');

COMMIT;

