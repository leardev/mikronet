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

            migrationBuilder.CreateIndex(
                name: "IX_TrafficEntries_Timestamp_Covering",
                table: "TrafficEntries",
                column: "Timestamp",
                filter: "\"IsRouterOriginated\" = false")
                .Annotation("Npgsql:IndexInclude", new[] { "DeviceId", "Application", "Protocol", "Port", "TxBytes", "RxBytes", "SourceIp", "SourceMac", "DestinationIp", "DestinationDomain", "DestinationAsn", "DestinationCountry" });
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropIndex(
                name: "IX_TrafficEntries_Timestamp_Covering",
                table: "TrafficEntries");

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
