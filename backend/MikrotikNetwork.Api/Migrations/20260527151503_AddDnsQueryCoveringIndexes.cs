using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddDnsQueryCoveringIndexes : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.CreateIndex(
                name: "IX_DnsQueries_Timestamp_ClientIp",
                table: "DnsQueries",
                columns: new[] { "Timestamp", "ClientIp" });

            migrationBuilder.CreateIndex(
                name: "IX_DnsQueries_Timestamp_Domain",
                table: "DnsQueries",
                columns: new[] { "Timestamp", "Domain" });
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropIndex(
                name: "IX_DnsQueries_Timestamp_ClientIp",
                table: "DnsQueries");

            migrationBuilder.DropIndex(
                name: "IX_DnsQueries_Timestamp_Domain",
                table: "DnsQueries");
        }
    }
}
