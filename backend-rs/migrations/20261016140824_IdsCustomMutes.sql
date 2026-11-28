START TRANSACTION;
ALTER TABLE "IdsSuppressions" ADD "RuleIds" text[] NOT NULL DEFAULT ('{}');

ALTER TABLE "IdsSuppressions" ADD "Clients" text[] NOT NULL DEFAULT ('{}');

ALTER TABLE "IdsSuppressions" ADD "Ports" character varying(200);

UPDATE "IdsSuppressions" SET
    "RuleIds" = CASE WHEN "RuleId" IS NULL THEN '{}' ELSE ARRAY["RuleId"] END,
    "Clients" = CASE WHEN "Client" IS NULL THEN '{}' ELSE ARRAY["Client"] END,
    "Ports" = "Port"::text;

ALTER TABLE "IdsSuppressions" DROP COLUMN "Client";

ALTER TABLE "IdsSuppressions" DROP COLUMN "RuleId";

ALTER TABLE "IdsSuppressions" DROP COLUMN "Port";

ALTER TABLE "IdsSuppressions" ADD "Name" character varying(100);

ALTER TABLE "IdsSuppressions" ADD "Enabled" boolean NOT NULL DEFAULT TRUE;

ALTER TABLE "IdsSuppressions" ADD "SourcePorts" character varying(200);

ALTER TABLE "IdsSuppressions" ADD "Protocol" character varying(10);

ALTER TABLE "IdsSuppressions" ADD "Direction" character varying(10);

ALTER TABLE "IdsSuppressions" ADD "MaxSeverity" integer;

ALTER TABLE "IdsIncidents" ADD "Inbound" boolean;

ALTER TABLE "IdsIncidents" ADD "SourcePort" integer;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261016140824_IdsCustomMutes', '11.0.0');

COMMIT;

