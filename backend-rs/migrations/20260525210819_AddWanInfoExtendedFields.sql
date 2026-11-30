START TRANSACTION;
ALTER TABLE "WanInfos" ADD "Dns3" character varying(45);

ALTER TABLE "WanInfos" ADD "Dns4" character varying(45);

ALTER TABLE "WanInfos" ADD "PublicIpv4" character varying(45);

ALTER TABLE "WanInfos" ADD "PublicIpv6" character varying(45);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260525210819_AddWanInfoExtendedFields', '11.0.0');

COMMIT;

