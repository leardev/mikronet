START TRANSACTION;
ALTER TABLE "Clients" ALTER COLUMN "Ipv6Address" TYPE character varying(500);

ALTER TABLE "ArpEntries" ALTER COLUMN "Ipv6Address" TYPE character varying(500);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260424100000_WidenIpv6AddressMultiple', '11.0.0');

COMMIT;

