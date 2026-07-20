using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddTrafficEntryPortProtocolApplicationIndex : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            // TrafficEntries has grown to tens of millions of rows, so a plain CreateIndex
            // would hold a lock that blocks writes for the duration of the build. CONCURRENTLY
            // avoids that but cannot run inside a transaction, hence suppressTransaction below.
            // IF NOT EXISTS makes this safe to re-run against environments where the index was
            // already created manually (e.g. production, applied ahead of this migration to
            // resolve an active incident).
            migrationBuilder.Sql(
                """
                CREATE INDEX CONCURRENTLY IF NOT EXISTS "IX_TrafficEntries_Port_Protocol_Application"
                ON "TrafficEntries" ("Port", "Protocol", "Application")
                WHERE "Port" IS NOT NULL;
                """,
                suppressTransaction: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.Sql(
                """
                DROP INDEX CONCURRENTLY IF EXISTS "IX_TrafficEntries_Port_Protocol_Application";
                """,
                suppressTransaction: true);
        }
    }
}
