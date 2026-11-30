START TRANSACTION;
ALTER TABLE "DnsQueries" SET (
    autovacuum_vacuum_insert_scale_factor = 0.02,
    autovacuum_vacuum_insert_threshold = 5000,
    autovacuum_analyze_scale_factor = 0.02
);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260809185531_TuneDnsQueriesAutovacuumInsertThresholds', '11.0.0');

COMMIT;

