START TRANSACTION;
DROP INDEX "IX_IdsIncidents_Key_ResolvedAt";

CREATE INDEX "IX_IdsIncidents_Open" ON "IdsIncidents" ("Severity") WHERE "ResolvedAt" IS NULL;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261014083535_IdsOpenIncidentIndex', '11.0.0');

COMMIT;

