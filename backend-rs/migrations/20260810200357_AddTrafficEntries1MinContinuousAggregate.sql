CREATE MATERIALIZED VIEW "TrafficEntries1Min"
WITH (timescaledb.continuous) AS
SELECT
    time_bucket(INTERVAL '1 minute', "Timestamp") AS "Bucket",
    "Application",
    "DeviceId",
    ("DestinationCountry" IS NOT NULL) AS "IsExternal",
    SUM("TxBytes") AS "TxBytes",
    SUM("RxBytes") AS "RxBytes"
FROM "TrafficEntries"
WHERE "IsRouterOriginated" = false
GROUP BY "Bucket", "Application", "DeviceId", "IsExternal"
WITH NO DATA;

SELECT add_continuous_aggregate_policy('"TrafficEntries1Min"',
    start_offset => INTERVAL '2 hours',
    end_offset => INTERVAL '1 minute',
    schedule_interval => INTERVAL '1 minute');

SELECT add_retention_policy('"TrafficEntries1Min"', INTERVAL '90 days');

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260810200357_AddTrafficEntries1MinContinuousAggregate', '11.0.0');

