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

            // Backfill SourceMac from ARP entries (IPv4 match) — batched to avoid timeout
            migrationBuilder.Sql("""
                UPDATE "TrafficEntries" t
                SET "SourceMac" = UPPER(a."MacAddress")
                FROM "ArpEntries" a
                WHERE t."SourceMac" IS NULL
                  AND t."SourceIp" IS NOT NULL
                  AND t."SourceIp" = a."IpAddress"
                """, suppressTransaction: true);

            // Backfill SourceMac from ARP entries (IPv6 match)
            migrationBuilder.Sql("""
                UPDATE "TrafficEntries" t
                SET "SourceMac" = UPPER(a."MacAddress")
                FROM "ArpEntries" a
                WHERE t."SourceMac" IS NULL
                  AND t."SourceIp" IS NOT NULL
                  AND a."Ipv6Address" IS NOT NULL
                  AND t."SourceIp" = ANY(string_to_array(a."Ipv6Address", ','))
                """, suppressTransaction: true);

            // Backfill router-originated entries using the Device's own MAC
            migrationBuilder.Sql("""
                UPDATE "TrafficEntries" t
                SET "SourceMac" = UPPER(d."MacAddress")
                FROM "Devices" d
                WHERE t."SourceMac" IS NULL
                  AND t."IsRouterOriginated" = true
                  AND t."DeviceId" = d."Id"
                  AND d."MacAddress" IS NOT NULL
                """, suppressTransaction: true);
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
