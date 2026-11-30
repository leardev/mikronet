START TRANSACTION;
ALTER TABLE "WanInfos" ADD "Ipv6Address" character varying(45);

ALTER TABLE "WanInfos" ADD "Ipv6Gateway" character varying(45);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260830132122_AddWanIpv6Fields', '11.0.0');

COMMIT;

