START TRANSACTION;

-- One-day chunks (new chunks only): retention and compression act on whole chunks, and the
-- current chunk, which takes every insert and stays uncompressed, holds a day instead of a week.
SELECT set_chunk_time_interval('"TrafficEntries"', INTERVAL '1 day');
SELECT set_chunk_time_interval('"DnsQueries"', INTERVAL '1 day');
SELECT set_chunk_time_interval('"LatencyMeasurements"', INTERVAL '1 day');
SELECT set_chunk_time_interval('"DeviceMetrics"', INTERVAL '1 day');
SELECT set_chunk_time_interval('"DeviceHealthReadings"', INTERVAL '1 day');
SELECT set_chunk_time_interval('"DevicePortSamples"', INTERVAL '1 day');
SELECT set_chunk_time_interval('"DeviceCounterSamples"', INTERVAL '1 day');

-- Columnar compression for chunks older than a day. Segment columns are the ones queries filter
-- or group by; "Id" is in the order so the primary keys stay enforceable.
ALTER TABLE "TrafficEntries" SET (timescaledb.compress,
    timescaledb.compress_segmentby = '"DeviceId", "Application"',
    timescaledb.compress_orderby = '"Timestamp" DESC, "Id"');
ALTER TABLE "DnsQueries" SET (timescaledb.compress,
    timescaledb.compress_segmentby = '"ClientIp"',
    timescaledb.compress_orderby = '"Timestamp" DESC, "Id"');
ALTER TABLE "LatencyMeasurements" SET (timescaledb.compress,
    timescaledb.compress_segmentby = '"MonitoredHostId"',
    timescaledb.compress_orderby = '"Timestamp" DESC, "Id"');
ALTER TABLE "DeviceMetrics" SET (timescaledb.compress,
    timescaledb.compress_segmentby = '"DeviceId"',
    timescaledb.compress_orderby = '"Timestamp" DESC, "Id"');
ALTER TABLE "DeviceHealthReadings" SET (timescaledb.compress,
    timescaledb.compress_segmentby = '"DeviceId", "Name"',
    timescaledb.compress_orderby = '"Timestamp" DESC');
ALTER TABLE "DevicePortSamples" SET (timescaledb.compress,
    timescaledb.compress_segmentby = '"DeviceId", "Port"',
    timescaledb.compress_orderby = '"Timestamp" DESC');
ALTER TABLE "DeviceCounterSamples" SET (timescaledb.compress,
    timescaledb.compress_segmentby = '"DeviceId", "Area", "Item"',
    timescaledb.compress_orderby = '"Timestamp" DESC');

SELECT add_compression_policy('"TrafficEntries"', INTERVAL '1 day');
SELECT add_compression_policy('"DnsQueries"', INTERVAL '1 day');
SELECT add_compression_policy('"LatencyMeasurements"', INTERVAL '1 day');
SELECT add_compression_policy('"DeviceMetrics"', INTERVAL '1 day');
SELECT add_compression_policy('"DeviceHealthReadings"', INTERVAL '1 day');
SELECT add_compression_policy('"DevicePortSamples"', INTERVAL '1 day');
SELECT add_compression_policy('"DeviceCounterSamples"', INTERVAL '1 day');

-- "IX_DnsQueries_Timestamp_Covering" leads with "Timestamp" and has no condition, so it serves every
-- scan this one did. ("IX_TrafficEntries_Timestamp" stays: that table's covering index is partial, and
-- create_hypertable added no time index of its own, as one already existed.)
DROP INDEX "IX_DnsQueries_Timestamp";

-- Lookups per name, client and type in 5-minute buckets, for the DNS page. The API reads raw rows
-- for the newest hour and the rollup before that. The policy looks back a day, so buckets missed
-- while background jobs were stalled are still filled (a refresh only processes buckets that
-- changed). Its retention follows retention.dnsQueries.days (synced hourly by the retention job).
CREATE MATERIALIZED VIEW "DnsQueries5Min"
WITH (timescaledb.continuous, timescaledb.materialized_only = true) AS
SELECT
    time_bucket(INTERVAL '5 minutes', "Timestamp") AS "Bucket",
    "Domain",
    "ClientIp",
    "QueryType",
    COUNT(*) AS "Queries",
    MAX("Timestamp") AS "LastSeen"
FROM "DnsQueries"
GROUP BY "Bucket", "Domain", "ClientIp", "QueryType"
WITH NO DATA;

SELECT set_chunk_time_interval('"DnsQueries5Min"', INTERVAL '1 day');

SELECT add_continuous_aggregate_policy('"DnsQueries5Min"',
    start_offset => INTERVAL '1 day',
    end_offset => INTERVAL '5 minutes',
    schedule_interval => INTERVAL '5 minutes');

SELECT add_retention_policy('"DnsQueries5Min"', INTERVAL '30 days');

COMMIT;
