using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddRetentionSettings : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.InsertData(
                table: "AppSettings",
                columns: new[] { "Key", "Value" },
                values: new object[] { "retention.deviceMetrics.days", "30" });

            migrationBuilder.InsertData(
                table: "AppSettings",
                columns: new[] { "Key", "Value" },
                values: new object[] { "retention.latency.days", "30" });

            migrationBuilder.InsertData(
                table: "AppSettings",
                columns: new[] { "Key", "Value" },
                values: new object[] { "retention.traffic.days", "14" });

            migrationBuilder.InsertData(
                table: "AppSettings",
                columns: new[] { "Key", "Value" },
                values: new object[] { "retention.geoTraffic.days", "30" });

            migrationBuilder.InsertData(
                table: "AppSettings",
                columns: new[] { "Key", "Value" },
                values: new object[] { "retention.arpEntries.days", "7" });
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DeleteData(table: "AppSettings", keyColumn: "Key", keyValue: "retention.deviceMetrics.days");
            migrationBuilder.DeleteData(table: "AppSettings", keyColumn: "Key", keyValue: "retention.latency.days");
            migrationBuilder.DeleteData(table: "AppSettings", keyColumn: "Key", keyValue: "retention.traffic.days");
            migrationBuilder.DeleteData(table: "AppSettings", keyColumn: "Key", keyValue: "retention.geoTraffic.days");
            migrationBuilder.DeleteData(table: "AppSettings", keyColumn: "Key", keyValue: "retention.arpEntries.days");
        }
    }
}
