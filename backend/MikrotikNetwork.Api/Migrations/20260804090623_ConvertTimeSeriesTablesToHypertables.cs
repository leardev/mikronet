using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class ConvertTimeSeriesTablesToHypertables : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropPrimaryKey(
                name: "PK_TrafficEntries",
                table: "TrafficEntries");

            migrationBuilder.DropPrimaryKey(
                name: "PK_LatencyMeasurements",
                table: "LatencyMeasurements");

            migrationBuilder.DropPrimaryKey(
                name: "PK_DnsQueries",
                table: "DnsQueries");

            migrationBuilder.DropPrimaryKey(
                name: "PK_DeviceMetrics",
                table: "DeviceMetrics");

            migrationBuilder.AddPrimaryKey(
                name: "PK_TrafficEntries",
                table: "TrafficEntries",
                columns: new[] { "Id", "Timestamp" });

            migrationBuilder.AddPrimaryKey(
                name: "PK_LatencyMeasurements",
                table: "LatencyMeasurements",
                columns: new[] { "Id", "Timestamp" });

            migrationBuilder.AddPrimaryKey(
                name: "PK_DnsQueries",
                table: "DnsQueries",
                columns: new[] { "Id", "Timestamp" });

            migrationBuilder.AddPrimaryKey(
                name: "PK_DeviceMetrics",
                table: "DeviceMetrics",
                columns: new[] { "Id", "Timestamp" });

            // Convert to TimescaleDB hypertables now that each PK includes the partitioning
            // column (Timestamp), as required by create_hypertable(). migrate_data => true
            // converts the table in place, copying any existing rows into chunks — no data
            // is dropped or lost. if_not_exists => true makes this safe to re-run (e.g. if a
            // deployment already has one of these converted via a manual/out-of-band fix).
            // This is a normal DDL operation and does not need to run outside the migration's
            // transaction (unlike e.g. CREATE INDEX CONCURRENTLY).
            migrationBuilder.Sql("""
                SELECT create_hypertable('"TrafficEntries"', by_range('Timestamp'), migrate_data => true, if_not_exists => true);
                """);
            migrationBuilder.Sql("""
                SELECT create_hypertable('"LatencyMeasurements"', by_range('Timestamp'), migrate_data => true, if_not_exists => true);
                """);
            migrationBuilder.Sql("""
                SELECT create_hypertable('"DnsQueries"', by_range('Timestamp'), migrate_data => true, if_not_exists => true);
                """);
            migrationBuilder.Sql("""
                SELECT create_hypertable('"DeviceMetrics"', by_range('Timestamp'), migrate_data => true, if_not_exists => true);
                """);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            // Converting a hypertable back into a plain table (and restoring the single-column
            // Id primary key) is not supported by TimescaleDB in-place, and isn't something this
            // app needs to support. Consistent with EnableTimescaleDb.Down(), this is intentionally
            // a no-op rather than a broken/destructive "best effort" revert. To roll back for real,
            // restore from a backup taken before this migration was applied.
            migrationBuilder.Sql("SELECT remove_retention_policy('\"TrafficEntries\"', if_exists => true);");
            migrationBuilder.Sql("SELECT remove_retention_policy('\"LatencyMeasurements\"', if_exists => true);");
            migrationBuilder.Sql("SELECT remove_retention_policy('\"DnsQueries\"', if_exists => true);");
            migrationBuilder.Sql("SELECT remove_retention_policy('\"DeviceMetrics\"', if_exists => true);");
        }
    }
}
