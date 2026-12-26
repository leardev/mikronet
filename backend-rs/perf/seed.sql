-- A week of history on top of the demo seed, which is too small to show slow queries. The volume, the
-- number of distinct values and their skew follow a busy home network at :scale 1; every value is made up.
-- Repeatable: the same rows every run, relative to today. run.sh calls it once per step:
--   step=prepare, then step=day for day=0..7 (days ago, all at the same time), then step=finish
\set ON_ERROR_STOP on
SET timezone = 'UTC';
SELECT :'step' = 'prepare' AS prepare, :'step' = 'day' AS day_step, :'step' = 'finish' AS finish \gset

\if :prepare
-- Timescale's own jobs (compression, rollups) would run in the middle of a measurement; done by hand below
SELECT count(*) AS paused_jobs FROM timescaledb_information.jobs j, LATERAL alter_job(j.job_id, scheduled => false) WHERE j.job_id >= 1000;

INSERT INTO "Clients" ("MacAddress","IpAddress","Hostname","Icon","Source","Interface","IsWired","IsConnected","TxRate","RxRate",
    "TxBytes","RxBytes","PrevTxBytes","PrevRxBytes","FirstSeenAt","LastSeenAt")
SELECT '02:00:00:00:00:' || lpad(to_hex(n), 2, '0'), '192.168.2.' || n, 'perf-client-' || n, "Icon", 'Mikrotik', 'bridge', true, true, 1000, 1000,
    1000000, 1000000, 0, 0, now() - interval '30 days', now()
FROM generate_series(1, 40) n, (SELECT "Icon" FROM "Clients" ORDER BY "Id" LIMIT 1) i;
CREATE UNLOGGED TABLE perf_client AS
  SELECT row_number() OVER (ORDER BY "Id") - 1 AS n, "Id" AS id, "IpAddress" AS ip, "MacAddress" AS mac FROM "Clients";

INSERT INTO "ClientSessions" ("ClientId","ConnectedAt","DisconnectedAt","TxBytes","RxBytes","IpAddress","Interface")
SELECT id, t, t + interval '40 minutes', 1000000, 9000000, ip, 'bridge'
FROM perf_client, generate_series(now() - interval '7 days', now() - interval '1 hour', interval '50 minutes') t;

INSERT INTO "IdsIncidents" ("Key","RuleId","Severity","Title","Detail","ClientKey","ClientIp","ClientMac","PeerIp","Port","Protocol",
    "FirstSeenAt","LastSeenAt","ResolvedAt","HitCount")
SELECT 'perf|' || i, 'port-scan', 1 + i % 3, 'Possible port scan', 'Generated for the performance run', c.mac, c.ip, c.mac, '198.18.0.' || i % 256, 443, 'TCP',
    now() - i * interval '13 minutes', now() - i * interval '13 minutes', now() - i * interval '12 minutes', 1 + i % 50
FROM generate_series(1, 750) i JOIN perf_client c ON c.n = i % 40;

INSERT INTO "GeoTrafficSummaries" ("BucketTime","CountryCode","CountryName","TxBytes","RxBytes","ConnectionCount")
SELECT date_trunc('hour', now()) - h * interval '1 hour', g.code, g.name, 5000000, 20000000, 100
FROM (SELECT DISTINCT "CountryCode" AS code, "CountryName" AS name FROM "GeoTrafficSummaries") g, generate_series(0, 167) h
ON CONFLICT DO NOTHING;

-- One row per day creates the chunks, which the parallel steps would otherwise block each other on
INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","TxBytes","RxBytes")
SELECT "Id", current_date - d * interval '1 day', 'HTTPS', 'TCP', 1, 1 FROM "Devices", generate_series(0, 7) d WHERE "Name" = 'Main Router';
INSERT INTO "DnsQueries" ("Timestamp","ClientIp","Domain","QueryType")
SELECT current_date - d * interval '1 day', '192.168.2.1', 'h0.site0.example', 'A' FROM generate_series(0, 7) d;
INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
SELECT "Id", current_date - d * interval '1 day', 10, false FROM "MonitoredHosts", generate_series(0, 7) d;
\endif

\if :day_step
SELECT setseed(:day / 10.0);
SELECT current_date - :day * interval '1 day' AS since, (750000 * :scale)::int AS traffic, (1000000 * :scale)::int AS dns \gset

-- Skew: most rows go to a few values (-ln(random()) * m has a mean of m), the rest evenly to a long tail
INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","SourceMac",
    "DestinationIp","DestinationDomain","DestinationAsn","DestinationCountry","IsRouterOriginated")
SELECT d."Id", r.at,
    CASE r.app WHEN 0 THEN 'HTTPS' WHEN 1 THEN 'DNS' WHEN 2 THEN 'HTTP' ELSE 'Perf App ' || r.app END,
    CASE WHEN r.app % 4 = 1 THEN 'UDP' ELSE 'TCP' END,
    CASE r.app WHEN 0 THEN 443 WHEN 1 THEN 53 WHEN 2 THEN 80 ELSE 1000 + r.app % 160 END,
    r.tx, r.rx, c.ip, c.mac,
    CASE WHEN r.dst % 5 = 1 THEN '2001:db8::' || to_hex(r.dst) ELSE '198.18.' || r.dst / 256 || '.' || r.dst % 256 END,
    CASE WHEN r.dst % 5 = 0 THEN NULL WHEN r.dst % 50 = 7 THEN 'h' || r.dst || '.netflix.com' ELSE 'h' || r.dst / 2 || '.site' || r.dst / 9 || '.example' END,
    'AS' || 4200000000 + r.dst % 1400 || ' Example Network ' || r.dst % 1400,
    CASE WHEN r.dst % 8 < 5 THEN (ARRAY['US','US','US','DE','DE','NL','GB','FR','JP','AU','CA','BR','SE'])[1 + r.dst % 13] END,
    r.router
FROM (
  -- A destination always belongs to the same application, as in real traffic: how far a rollup by
  -- application and destination shrinks the rows depends on it
  SELECT *, CASE WHEN dst < 600 THEN dst / 3 WHEN dst % 4 = 0 THEN 0 ELSE dst % 200 END AS app FROM (
  -- Rows come in batches, one per poll
  SELECT :'since'::timestamptz + (floor(i * 86400.0 / :traffic / 5) * 5 + 1) * interval '1 second' AS at,
      CASE WHEN random() < 0.97 THEN floor(-ln(1 - random()) * 35)::int ELSE floor(random() * 11000)::int END AS dst,
      least(39, floor(-ln(1 - random()) * 5))::int AS client,
      floor(random() * 2e6)::bigint AS tx, floor(random() * 1e7)::bigint AS rx, random() < 0.15 AS router
  FROM generate_series(0, :traffic - 1) i) t
) r JOIN perf_client c ON c.n = r.client JOIN "Devices" d ON d."Name" = 'Main Router'
WHERE r.at < now();

INSERT INTO "DnsQueries" ("Timestamp","ClientIp","Domain","QueryType")
SELECT r.at, c.ip, 'h' || r.d % 7 || '.service.site' || r.d || '.example', (ARRAY['A','AAAA','HTTPS','A','AAAA','PTR'])[1 + r.d % 6]
FROM (
  -- A tail of its own per day: the number of distinct domains grows with the time range
  SELECT :'since'::timestamptz + (i * 86400.0 / :dns + 1) * interval '1 second' AS at,
      CASE WHEN random() < 0.95 THEN floor(-ln(1 - random()) * 3)::int ELSE 100 + :day * 1500 + floor(random() * 2200)::int END AS d,
      least(37, floor(-ln(1 - random()) * 1.5))::int AS client
  FROM generate_series(0, :dns - 1) i
) r JOIN perf_client c ON c.n = r.client
WHERE r.at < now();

INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
SELECT h."Id", t, 5 + random() * 20, false
FROM "MonitoredHosts" h, generate_series(:'since'::timestamptz + interval '1 second', least(now(), :'since'::timestamptz + interval '1 day' - interval '1 second'), interval '3 seconds') t;

INSERT INTO "DeviceHealthReadings" ("DeviceId","Name","Timestamp","Value")
SELECT s."DeviceId", s."Name", t, 40 + random() * 10
FROM (SELECT DISTINCT "DeviceId", "Name" FROM "DeviceHealthReadings") s, generate_series(:'since'::timestamptz, least(now(), :'since'::timestamptz + interval '1 day' - interval '1 second'), interval '80 seconds') t
ON CONFLICT DO NOTHING;

-- As in a running installation, where days before yesterday are compressed
SELECT :day >= 2 AS compress \gset
\if :compress
SELECT count(compress_chunk(c, if_not_compressed => true)) AS compressed_chunks
FROM unnest(ARRAY['"TrafficEntries"', '"DnsQueries"', '"LatencyMeasurements"']::regclass[]) t,
    show_chunks(t, newer_than => :'since'::timestamptz, older_than => :'since'::timestamptz + interval '1 day') c;
\endif
\endif

\if :finish
DROP TABLE perf_client;
-- Every rollup, also ones added later: an empty one would make its endpoints look fast
SELECT format('CALL refresh_continuous_aggregate(%L, NULL, NULL)', format('%I', view_name)) FROM timescaledb_information.continuous_aggregates \gexec
VACUUM ANALYZE;
-- Otherwise Postgres still writes the new rows to disk while the first endpoints are measured
CHECKPOINT;
CREATE EXTENSION IF NOT EXISTS pg_stat_statements;
SELECT hypertable_name, approximate_row_count(format('%I', hypertable_name)::regclass) AS rows, num_chunks FROM timescaledb_information.hypertables ORDER BY 1;
\endif
