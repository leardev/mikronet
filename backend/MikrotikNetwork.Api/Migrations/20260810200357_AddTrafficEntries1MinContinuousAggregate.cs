using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddTrafficEntries1MinContinuousAggregate : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            // Pre-aggregates TrafficEntries to 1-minute buckets per (Application, DeviceId,
            // is-external) so GetTrafficTimeline's wider windows (6h/24h/7d/>7d) can scan
            // thousands of rows instead of hundreds of thousands. TimescaleDB's real-time
            // aggregation transparently unions in the still-raw tail since the last refresh, so
            // results stay current between policy runs. CREATE MATERIALIZED VIEW ... WITH
            // (timescaledb.continuous) and CALL refresh_continuous_aggregate cannot run inside a
            // transaction block, hence suppressTransaction (same reason as the CONCURRENTLY
            // index migrations).
            migrationBuilder.Sql(
                """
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
                """,
                suppressTransaction: true);

            // Keeps the aggregate current: re-checks the trailing 2h window (covers normal
            // poll/insert latency) every minute, refreshing up to 1 minute behind "now" so the
            // bucket being refreshed is always fully closed.
            migrationBuilder.Sql(
                """
                SELECT add_continuous_aggregate_policy('"TrafficEntries1Min"',
                    start_offset => INTERVAL '2 hours',
                    end_offset => INTERVAL '1 minute',
                    schedule_interval => INTERVAL '1 minute');
                """,
                suppressTransaction: true);

            // Bounds the aggregate's own growth independently of the raw-table retention
            // setting — rollups are cheap to keep far longer than raw rows.
            migrationBuilder.Sql(
                """
                SELECT add_retention_policy('"TrafficEntries1Min"', INTERVAL '90 days');
                """,
                suppressTransaction: true);

            // Deliberately no historical backfill here: refresh_continuous_aggregate() over a
            // wide range is a single unchunked operation, and Migrate() runs inline at app
            // startup (Program.cs) inside a 5-minute command timeout that blocks the whole pod
            // from becoming ready — a slow backfill would turn this into the same kind of
            // startup failure as the crash-loop bug this investigation started with. Until
            // backfilled, the view has no historical rows; GetTimelineFromAggregateAsync's
            // ranges will look empty/partial for older data (the current-time end is still
            // covered by real-time aggregation). Backfill manually and separately, in small
            // chunks (each CALL is its own top-level statement/transaction — it cannot run
            // inside a DO block or another transaction), e.g. via psql's \gexec:
            //   SELECT format('CALL refresh_continuous_aggregate(''"TrafficEntries1Min"'', %L, %L);', d, d + interval '1 day')
            //   FROM generate_series(now() - interval '90 days', now() - interval '1 day', interval '1 day') d;
            //   \gexec
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.Sql(
                "SELECT remove_retention_policy('\"TrafficEntries1Min\"', if_exists => true);",
                suppressTransaction: true);

            migrationBuilder.Sql(
                "SELECT remove_continuous_aggregate_policy('\"TrafficEntries1Min\"', if_exists => true);",
                suppressTransaction: true);

            migrationBuilder.Sql(
                "DROP MATERIALIZED VIEW IF EXISTS \"TrafficEntries1Min\";",
                suppressTransaction: true);
        }
    }
}
