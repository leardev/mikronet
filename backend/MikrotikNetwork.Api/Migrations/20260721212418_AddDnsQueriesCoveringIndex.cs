using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddDnsQueriesCoveringIndex : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropIndex(
                name: "IX_DnsQueries_Timestamp_ClientIp",
                table: "DnsQueries");

            migrationBuilder.DropIndex(
                name: "IX_DnsQueries_Timestamp_Domain",
                table: "DnsQueries");

            // DnsQueries can grow just as large as TrafficEntries, so a plain CreateIndex
            // would hold a lock that blocks writes for the duration of the build. CONCURRENTLY
            // avoids that but cannot run inside a transaction, hence suppressTransaction below.
            migrationBuilder.Sql(
                """
                CREATE INDEX CONCURRENTLY IF NOT EXISTS "IX_DnsQueries_Timestamp_Covering"
                ON "DnsQueries" ("Timestamp")
                INCLUDE ("ClientIp", "Domain");
                """,
                suppressTransaction: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.Sql(
                """
                DROP INDEX CONCURRENTLY IF EXISTS "IX_DnsQueries_Timestamp_Covering";
                """,
                suppressTransaction: true);

            migrationBuilder.CreateIndex(
                name: "IX_DnsQueries_Timestamp_ClientIp",
                table: "DnsQueries",
                columns: new[] { "Timestamp", "ClientIp" });

            migrationBuilder.CreateIndex(
                name: "IX_DnsQueries_Timestamp_Domain",
                table: "DnsQueries",
                columns: new[] { "Timestamp", "Domain" });
        }
    }
}
