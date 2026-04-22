using System;
using Microsoft.EntityFrameworkCore.Migrations;
using Npgsql.EntityFrameworkCore.PostgreSQL.Metadata;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddUnifiedClient : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.CreateTable(
                name: "Clients",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    MacAddress = table.Column<string>(type: "character varying(17)", maxLength: 17, nullable: false),
                    IpAddress = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    Hostname = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: true),
                    DisplayName = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: true),
                    Icon = table.Column<string>(type: "character varying(30)", maxLength: 30, nullable: false),
                    MacVendor = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: true),
                    Source = table.Column<string>(type: "character varying(20)", maxLength: 20, nullable: false),
                    Interface = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    IsWired = table.Column<bool>(type: "boolean", nullable: true),
                    WifiTechnology = table.Column<string>(type: "character varying(20)", maxLength: 20, nullable: true),
                    WifiChannel = table.Column<int>(type: "integer", nullable: true),
                    LinkSpeedMbps = table.Column<int>(type: "integer", nullable: true),
                    Rssi = table.Column<int>(type: "integer", nullable: true),
                    Signal = table.Column<int>(type: "integer", nullable: true),
                    TxRate = table.Column<long>(type: "bigint", nullable: false),
                    RxRate = table.Column<long>(type: "bigint", nullable: false),
                    TxBytes = table.Column<long>(type: "bigint", nullable: false),
                    RxBytes = table.Column<long>(type: "bigint", nullable: false),
                    PrevTxBytes = table.Column<long>(type: "bigint", nullable: false),
                    PrevRxBytes = table.Column<long>(type: "bigint", nullable: false),
                    UptimeSeconds = table.Column<long>(type: "bigint", nullable: true),
                    FirstSeenAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    LastSeenAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_Clients", x => x.Id);
                });

            migrationBuilder.CreateIndex(
                name: "IX_Clients_IpAddress",
                table: "Clients",
                column: "IpAddress");

            migrationBuilder.CreateIndex(
                name: "IX_Clients_MacAddress",
                table: "Clients",
                column: "MacAddress",
                unique: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropTable(
                name: "Clients");
        }
    }
}
