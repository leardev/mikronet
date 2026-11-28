START TRANSACTION;
ALTER TABLE "TrafficEntries" ADD "DestinationAsn" character varying(200);

ALTER TABLE "TrafficEntries" ADD "DestinationDomain" character varying(255);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260422220212_AddTrafficDomainAndAsn', '11.0.0');

COMMIT;

