START TRANSACTION;
ALTER TABLE "ArpEntries" ALTER COLUMN "Ipv6Address" TYPE text;

ALTER TABLE "Clients" ALTER COLUMN "Ipv6Address" TYPE text;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260424220000_Ipv6AddressToText', '11.0.0');

COMMIT;

