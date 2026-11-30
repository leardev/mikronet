START TRANSACTION;
ALTER TABLE "TrafficEntries" SET (
    autovacuum_vacuum_insert_scale_factor = 0.02,
    autovacuum_vacuum_insert_threshold = 5000,
    autovacuum_analyze_scale_factor = 0.01,
    autovacuum_analyze_threshold = 5000
);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260809190618_TuneTrafficEntriesAutovacuumInsertThresholds', '11.0.0');

COMMIT;

