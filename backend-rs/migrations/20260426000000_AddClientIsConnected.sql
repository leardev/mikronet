START TRANSACTION;
ALTER TABLE "Clients" ADD "IsConnected" boolean NOT NULL DEFAULT FALSE;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260426000000_AddClientIsConnected', '11.0.0');

COMMIT;

