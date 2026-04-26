using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class Ipv6AddressToText : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            // Remove the varchar limit entirely — use PostgreSQL text (unlimited).
            // RouterOS ND cache can accumulate large numbers of privacy-extension addresses;
            // the polling code now caps at 10 per MAC, but text avoids any future overflow.
            migrationBuilder.AlterColumn<string>(
                name: "Ipv6Address",
                table: "ArpEntries",
                type: "text",
                nullable: true,
                oldClrType: typeof(string),
                oldType: "character varying(2000)",
                oldMaxLength: 2000,
                oldNullable: true);

            migrationBuilder.AlterColumn<string>(
                name: "Ipv6Address",
                table: "Clients",
                type: "text",
                nullable: true,
                oldClrType: typeof(string),
                oldType: "character varying(2000)",
                oldMaxLength: 2000,
                oldNullable: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.AlterColumn<string>(
                name: "Ipv6Address",
                table: "ArpEntries",
                type: "character varying(2000)",
                maxLength: 2000,
                nullable: true,
                oldClrType: typeof(string),
                oldType: "text",
                oldNullable: true);

            migrationBuilder.AlterColumn<string>(
                name: "Ipv6Address",
                table: "Clients",
                type: "character varying(2000)",
                maxLength: 2000,
                nullable: true,
                oldClrType: typeof(string),
                oldType: "text",
                oldNullable: true);
        }
    }
}
