START TRANSACTION;

-- Traffic per client in 5-minute buckets, for the "By Client" timeline. The API reads raw rows for the
-- newest hour and the rollup before that. The policy looks back a day, so buckets missed while
-- background jobs were stalled are still filled (a refresh only processes buckets that changed).
-- Its retention follows retention.traffic.days (synced hourly by the retention job).
CREATE MATERIALIZED VIEW "TrafficTalkers5Min"
WITH (timescaledb.continuous, timescaledb.materialized_only = true) AS
SELECT
    time_bucket(INTERVAL '5 minutes', "Timestamp") AS "Bucket",
    "SourceMac",
    "SourceIp",
    "DeviceId",
    ("DestinationCountry" IS NOT NULL) AS "IsExternal",
    SUM("TxBytes") AS "TxBytes",
    SUM("RxBytes") AS "RxBytes",
    MAX("Timestamp") AS "LastSeen"
FROM "TrafficEntries"
WHERE "IsRouterOriginated" = false AND ("SourceMac" IS NOT NULL OR "SourceIp" IS NOT NULL)
GROUP BY "Bucket", "SourceMac", "SourceIp", "DeviceId", "IsExternal"
WITH NO DATA;

SELECT set_chunk_time_interval('"TrafficTalkers5Min"', INTERVAL '1 day');

SELECT add_continuous_aggregate_policy('"TrafficTalkers5Min"',
    start_offset => INTERVAL '1 day',
    end_offset => INTERVAL '5 minutes',
    schedule_interval => INTERVAL '5 minutes');

SELECT add_retention_policy('"TrafficTalkers5Min"', INTERVAL '14 days');

COMMIT;
