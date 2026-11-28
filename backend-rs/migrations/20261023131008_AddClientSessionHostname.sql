START TRANSACTION;
ALTER TABLE "ClientSessions" ADD "Hostname" character varying(200);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261023131008_AddClientSessionHostname', '11.0.0');

COMMIT;

