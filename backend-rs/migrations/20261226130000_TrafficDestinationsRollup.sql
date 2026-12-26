START TRANSACTION;

-- Traffic per application and destination in hourly buckets, for the applications list. The API reads raw
-- rows for the hour before the current one and the current hour, and the rollup before that. The policy
-- looks back a day, so buckets missed while background jobs were stalled are still filled (a refresh only
-- processes buckets that changed). Its retention follows retention.traffic.days (synced hourly by the
-- retention job). Every query reads whole time ranges, so an index per column would only cost space.
CREATE MATERIALIZED VIEW "TrafficDestinations1Hour"
WITH (timescaledb.continuous, timescaledb.materialized_only = true, timescaledb.create_group_indexes = false) AS
SELECT
    time_bucket(INTERVAL '1 hour', "Timestamp") AS "Bucket",
    "DeviceId",
    "Application",
    "DestinationDomain",
    "DestinationIp",
    "DestinationAsn",
    "DestinationCountry",
    "Port",
    "Protocol",
    SUM("TxBytes") AS "TxBytes",
    SUM("RxBytes") AS "RxBytes"
FROM "TrafficEntries"
WHERE "IsRouterOriginated" = false
GROUP BY "Bucket", "DeviceId", "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "DestinationCountry", "Port", "Protocol"
WITH NO DATA;

SELECT set_chunk_time_interval('"TrafficDestinations1Hour"', INTERVAL '1 day');

SELECT add_continuous_aggregate_policy('"TrafficDestinations1Hour"',
    start_offset => INTERVAL '1 day',
    end_offset => INTERVAL '5 minutes',
    schedule_interval => INTERVAL '15 minutes');

SELECT add_retention_policy('"TrafficDestinations1Hour"', INTERVAL '14 days');

COMMIT;
