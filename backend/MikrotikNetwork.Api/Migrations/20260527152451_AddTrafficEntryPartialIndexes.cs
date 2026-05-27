using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddTrafficEntryPartialIndexes : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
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

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropIndex(
                name: "IX_TrafficEntries_Timestamp_Application",
                table: "TrafficEntries");

            migrationBuilder.DropIndex(
                name: "IX_TrafficEntries_Timestamp_DestinationCountry",
                table: "TrafficEntries");
        }
    }
}
