START TRANSACTION;
CREATE EXTENSION IF NOT EXISTS timescaledb CASCADE;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260526120000_EnableTimescaleDb', '11.0.0');

COMMIT;

