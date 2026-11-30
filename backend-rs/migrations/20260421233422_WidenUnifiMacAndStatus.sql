START TRANSACTION;
ALTER TABLE "UnifiDevices" ALTER COLUMN "Status" TYPE character varying(50);

ALTER TABLE "UnifiDevices" ALTER COLUMN "Mac" TYPE character varying(50);

ALTER TABLE "UnifiClients" ALTER COLUMN "Mac" TYPE character varying(50);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260421233422_WidenUnifiMacAndStatus', '11.0.0');

COMMIT;

