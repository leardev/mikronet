START TRANSACTION;
ALTER TABLE "Clients" ADD "DhcpVendorClass" character varying(100);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261013194529_AddClientDhcpVendorClass', '11.0.0');

COMMIT;

