START TRANSACTION;
ALTER TABLE "Clients" ADD "LinkLocalIpv6" character varying(45);

ALTER TABLE "ArpEntries" ADD "LinkLocalIpv6" character varying(45);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260525222219_AddLinkLocalIpv6', '11.0.0');

COMMIT;

