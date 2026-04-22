using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddTrafficDomainAndAsn : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.AddColumn<string>(
                name: "DestinationAsn",
                table: "TrafficEntries",
                type: "character varying(200)",
                maxLength: 200,
                nullable: true);

            migrationBuilder.AddColumn<string>(
                name: "DestinationDomain",
                table: "TrafficEntries",
                type: "character varying(255)",
                maxLength: 255,
                nullable: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropColumn(
                name: "DestinationAsn",
                table: "TrafficEntries");

            migrationBuilder.DropColumn(
                name: "DestinationDomain",
                table: "TrafficEntries");
        }
    }
}
