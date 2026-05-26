using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class EnableTimescaleDb : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            // Enable TimescaleDB extension (no-op if already enabled)
            migrationBuilder.Sql("CREATE EXTENSION IF NOT EXISTS timescaledb CASCADE;");

            // Convert TrafficEntries to a hypertable partitioned by Timestamp.
            // chunk_time_interval of 1 day gives good query performance for 14-day retention.
            // migrate_data => true converts existing rows into chunks.
            migrationBuilder.Sql("""
                SELECT create_hypertable(
                    '"TrafficEntries"',
                    'Timestamp',
                    chunk_time_interval => INTERVAL '1 day',
                    migrate_data => true,
                    if_not_exists => true
                );
                """);

            // Enable native columnar compression on aged chunks.
            // Segment by DeviceId and Application for optimal query patterns.
            migrationBuilder.Sql("""
                ALTER TABLE "TrafficEntries" SET (
                    timescaledb.compress,
                    timescaledb.compress_segmentby = 'DeviceId,Application',
                    timescaledb.compress_orderby = '"Timestamp" DESC'
                );
                """);

            // Compress chunks older than 2 days automatically (background job).
            migrationBuilder.Sql("""
                SELECT add_compression_policy('"TrafficEntries"', INTERVAL '2 days', if_not_exists => true);
                """);

            // Automatic retention: drop chunks older than the configured retention period.
            // This replaces row-by-row DELETE in DataRetentionService for TrafficEntries.
            migrationBuilder.Sql("""
                SELECT add_retention_policy('"TrafficEntries"', INTERVAL '14 days', if_not_exists => true);
                """);

            // Add a standalone Timestamp index — most traffic queries filter by time range
            // without a DeviceId filter. On a hypertable this becomes a per-chunk index.
            migrationBuilder.CreateIndex(
                name: "IX_TrafficEntries_Timestamp",
                table: "TrafficEntries",
                column: "Timestamp");

            // Also convert DeviceMetrics and LatencyMeasurements — high-volume time-series tables.
            migrationBuilder.Sql("""
                SELECT create_hypertable(
                    '"DeviceMetrics"',
                    'Timestamp',
                    chunk_time_interval => INTERVAL '1 day',
                    migrate_data => true,
                    if_not_exists => true
                );
                """);

            migrationBuilder.Sql("""
                ALTER TABLE "DeviceMetrics" SET (
                    timescaledb.compress,
                    timescaledb.compress_segmentby = 'DeviceId',
                    timescaledb.compress_orderby = '"Timestamp" DESC'
                );
                """);

            migrationBuilder.Sql("""
                SELECT add_compression_policy('"DeviceMetrics"', INTERVAL '2 days', if_not_exists => true);
                """);

            migrationBuilder.Sql("""
                SELECT add_retention_policy('"DeviceMetrics"', INTERVAL '30 days', if_not_exists => true);
                """);

            migrationBuilder.Sql("""
                SELECT create_hypertable(
                    '"LatencyMeasurements"',
                    'Timestamp',
                    chunk_time_interval => INTERVAL '1 day',
                    migrate_data => true,
                    if_not_exists => true
                );
                """);

            migrationBuilder.Sql("""
                ALTER TABLE "LatencyMeasurements" SET (
                    timescaledb.compress,
                    timescaledb.compress_segmentby = 'MonitoredHostId',
                    timescaledb.compress_orderby = '"Timestamp" DESC'
                );
                """);

            migrationBuilder.Sql("""
                SELECT add_compression_policy('"LatencyMeasurements"', INTERVAL '2 days', if_not_exists => true);
                """);

            migrationBuilder.Sql("""
                SELECT add_retention_policy('"LatencyMeasurements"', INTERVAL '30 days', if_not_exists => true);
                """);

            // DnsQueries — high-volume append-only DNS syslog (30-day retention).
            migrationBuilder.Sql("""
                SELECT create_hypertable(
                    '"DnsQueries"',
                    'Timestamp',
                    chunk_time_interval => INTERVAL '1 day',
                    migrate_data => true,
                    if_not_exists => true
                );
                """);

            migrationBuilder.Sql("""
                ALTER TABLE "DnsQueries" SET (
                    timescaledb.compress,
                    timescaledb.compress_segmentby = 'ClientIp',
                    timescaledb.compress_orderby = '"Timestamp" DESC'
                );
                """);

            migrationBuilder.Sql("""
                SELECT add_compression_policy('"DnsQueries"', INTERVAL '2 days', if_not_exists => true);
                """);

            migrationBuilder.Sql("""
                SELECT add_retention_policy('"DnsQueries"', INTERVAL '30 days', if_not_exists => true);
                """);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            // TimescaleDB hypertable conversion is not easily reversible.
            // Dropping the extension would destroy the data; this is intentionally a no-op.
            // To revert, recreate the table as a regular table and copy data back.
            migrationBuilder.Sql("SELECT remove_retention_policy('\"TrafficEntries\"', if_exists => true);");
            migrationBuilder.Sql("SELECT remove_compression_policy('\"TrafficEntries\"', if_exists => true);");
        }
    }
}
