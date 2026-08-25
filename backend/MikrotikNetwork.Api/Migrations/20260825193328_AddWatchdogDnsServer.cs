using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddWatchdogDnsServer : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.AddColumn<string>(
                name: "DnsServer",
                table: "WatchdogTargets",
                type: "character varying(100)",
                maxLength: 100,
                nullable: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropColumn(
                name: "DnsServer",
                table: "WatchdogTargets");
        }
    }
}
