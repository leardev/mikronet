using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddTrafficEntryCoveringIndex : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropIndex(
                name: "IX_TrafficEntries_Timestamp_Application",
                table: "TrafficEntries");

            migrationBuilder.DropIndex(
                name: "IX_TrafficEntries_Timestamp_DestinationCountry",
                table: "TrafficEntries");

            // TrafficEntries has grown to tens of millions of rows, so a plain CreateIndex
            // would hold a lock that blocks writes for the duration of the build. CONCURRENTLY
            // avoids that but cannot run inside a transaction, hence suppressTransaction below.
            migrationBuilder.Sql(
                """
                CREATE INDEX CONCURRENTLY IF NOT EXISTS "IX_TrafficEntries_Timestamp_Covering"
                ON "TrafficEntries" ("Timestamp")
                INCLUDE ("DeviceId", "Application", "Protocol", "Port", "TxBytes", "RxBytes", "SourceIp", "SourceMac", "DestinationIp", "DestinationDomain", "DestinationAsn", "DestinationCountry")
                WHERE "IsRouterOriginated" = false;
                """,
                suppressTransaction: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.Sql(
                """
                DROP INDEX CONCURRENTLY IF EXISTS "IX_TrafficEntries_Timestamp_Covering";
                """,
                suppressTransaction: true);

            migrationBuilder.CreateIndex(
                name: "IX_TrafficEntries_Timestamp_Application",
                table: "TrafficEntries",
                columns: new[] { "Timestamp", "Application" },
                filter: "\"IsRouterOriginated\" = false");

            migrationBuilder.CreateIndex(
                name: "IX_TrafficEntries_Timestamp_DestinationCountry",
                table: "TrafficEntries",
                columns: new[] { "Timestamp", "DestinationCountry" },
                filter: "\"IsRouterOriginated\" = false");
        }
    }
}
