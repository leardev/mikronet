using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddWanInfoExtendedFields : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.AddColumn<string>(
                name: "Dns3",
                table: "WanInfos",
                type: "character varying(45)",
                maxLength: 45,
                nullable: true);

            migrationBuilder.AddColumn<string>(
                name: "Dns4",
                table: "WanInfos",
                type: "character varying(45)",
                maxLength: 45,
                nullable: true);

            migrationBuilder.AddColumn<string>(
                name: "PublicIpv4",
                table: "WanInfos",
                type: "character varying(45)",
                maxLength: 45,
                nullable: true);

            migrationBuilder.AddColumn<string>(
                name: "PublicIpv6",
                table: "WanInfos",
                type: "character varying(45)",
                maxLength: 45,
                nullable: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropColumn(
                name: "Dns3",
                table: "WanInfos");

            migrationBuilder.DropColumn(
                name: "Dns4",
                table: "WanInfos");

            migrationBuilder.DropColumn(
                name: "PublicIpv4",
                table: "WanInfos");

            migrationBuilder.DropColumn(
                name: "PublicIpv6",
                table: "WanInfos");
        }
    }
}
