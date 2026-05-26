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

            // NOTE:
            // The initial TimescaleDB rollout attempted immediate hypertable conversion,
            // but current table keys/indexes are not compatible with Timescale's unique-index
            // constraints on partitioned time columns, which causes startup migration failures.
            // Keep this migration focused on extension enablement so fresh database startup is reliable.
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
