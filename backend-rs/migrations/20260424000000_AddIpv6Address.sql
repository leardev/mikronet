START TRANSACTION;
ALTER TABLE "ArpEntries" ADD "Ipv6Address" character varying(45);

ALTER TABLE "Clients" ADD "Ipv6Address" character varying(45);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260424000000_AddIpv6Address', '11.0.0');

COMMIT;

