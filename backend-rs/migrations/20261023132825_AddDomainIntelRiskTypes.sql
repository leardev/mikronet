START TRANSACTION;
ALTER TABLE "DomainCategoryCache" ADD "Application" character varying(100);

ALTER TABLE "DomainCategoryCache" ADD "RiskTypesJson" text NOT NULL DEFAULT '[]';

UPDATE "DomainCategoryCache" SET "ExpiresAt" = NOW()

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261023132825_AddDomainIntelRiskTypes', '11.0.0');

COMMIT;

