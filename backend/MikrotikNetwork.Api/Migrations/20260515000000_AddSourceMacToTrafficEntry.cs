using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddSourceMacToTrafficEntry : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.AddColumn<string>(
                name: "SourceMac",
                table: "TrafficEntries",
                type: "character varying(17)",
                maxLength: 17,
                nullable: true);

            migrationBuilder.CreateIndex(
                name: "IX_TrafficEntries_SourceMac",
                table: "TrafficEntries",
                column: "SourceMac");

            // Backfill SourceMac from ARP entries for existing traffic data
            migrationBuilder.Sql("""
                UPDATE "TrafficEntries" t
                SET "SourceMac" = UPPER(a."MacAddress")
                FROM "ArpEntries" a
                WHERE t."SourceMac" IS NULL
                  AND t."SourceIp" IS NOT NULL
                  AND (t."SourceIp" = a."IpAddress"
                       OR t."SourceIp" = ANY(string_to_array(a."Ipv6Address", ',')))
                """);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropIndex(
                name: "IX_TrafficEntries_SourceMac",
                table: "TrafficEntries");

            migrationBuilder.DropColumn(
                name: "SourceMac",
                table: "TrafficEntries");
        }
    }
}
