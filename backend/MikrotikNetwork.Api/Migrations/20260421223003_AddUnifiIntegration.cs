using System;
using Microsoft.EntityFrameworkCore.Migrations;
using Npgsql.EntityFrameworkCore.PostgreSQL.Metadata;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddUnifiIntegration : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.CreateTable(
                name: "UnifiConfigs",
                columns: table => new
                {
                    Id = table.Column<Guid>(type: "uuid", nullable: false),
                    ApiHost = table.Column<string>(type: "character varying(500)", maxLength: 500, nullable: false),
                    EncryptedApiKey = table.Column<string>(type: "character varying(500)", maxLength: 500, nullable: false),
                    SiteName = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: true),
                    Enabled = table.Column<bool>(type: "boolean", nullable: false),
                    PollingIntervalSeconds = table.Column<int>(type: "integer", nullable: false),
                    ConnectionStatus = table.Column<string>(type: "character varying(20)", maxLength: 20, nullable: false),
                    CreatedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    LastPolledAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_UnifiConfigs", x => x.Id);
                });

            migrationBuilder.CreateTable(
                name: "UnifiClients",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    UnifiConfigId = table.Column<Guid>(type: "uuid", nullable: false),
                    Hostname = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: true),
                    Ip = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    Mac = table.Column<string>(type: "character varying(17)", maxLength: 17, nullable: false),
                    Rssi = table.Column<int>(type: "integer", nullable: true),
                    Signal = table.Column<int>(type: "integer", nullable: true),
                    UptimeSeconds = table.Column<long>(type: "bigint", nullable: true),
                    TxBytes = table.Column<long>(type: "bigint", nullable: true),
                    RxBytes = table.Column<long>(type: "bigint", nullable: true),
                    IsWired = table.Column<bool>(type: "boolean", nullable: false),
                    LastSeenAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_UnifiClients", x => x.Id);
                    table.ForeignKey(
                        name: "FK_UnifiClients_UnifiConfigs_UnifiConfigId",
                        column: x => x.UnifiConfigId,
                        principalTable: "UnifiConfigs",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateTable(
                name: "UnifiDevices",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    UnifiConfigId = table.Column<Guid>(type: "uuid", nullable: false),
                    Name = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: true),
                    Mac = table.Column<string>(type: "character varying(17)", maxLength: 17, nullable: false),
                    Model = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: true),
                    FirmwareVersion = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    Status = table.Column<string>(type: "character varying(20)", maxLength: 20, nullable: false),
                    Ip = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    UptimeSeconds = table.Column<long>(type: "bigint", nullable: true),
                    DeviceType = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    LastSeenAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_UnifiDevices", x => x.Id);
                    table.ForeignKey(
                        name: "FK_UnifiDevices_UnifiConfigs_UnifiConfigId",
                        column: x => x.UnifiConfigId,
                        principalTable: "UnifiConfigs",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateTable(
                name: "UnifiNetworks",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    UnifiConfigId = table.Column<Guid>(type: "uuid", nullable: false),
                    Name = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: false),
                    Subnet = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: true),
                    VlanId = table.Column<int>(type: "integer", nullable: true),
                    Purpose = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    DhcpEnabled = table.Column<bool>(type: "boolean", nullable: false),
                    DhcpRange = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: true),
                    LastUpdatedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_UnifiNetworks", x => x.Id);
                    table.ForeignKey(
                        name: "FK_UnifiNetworks_UnifiConfigs_UnifiConfigId",
                        column: x => x.UnifiConfigId,
                        principalTable: "UnifiConfigs",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateIndex(
                name: "IX_UnifiClients_UnifiConfigId_Mac",
                table: "UnifiClients",
                columns: new[] { "UnifiConfigId", "Mac" },
                unique: true);

            migrationBuilder.CreateIndex(
                name: "IX_UnifiDevices_UnifiConfigId_Mac",
                table: "UnifiDevices",
                columns: new[] { "UnifiConfigId", "Mac" },
                unique: true);

            migrationBuilder.CreateIndex(
                name: "IX_UnifiNetworks_UnifiConfigId_Name",
                table: "UnifiNetworks",
                columns: new[] { "UnifiConfigId", "Name" },
                unique: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropTable(
                name: "UnifiClients");

            migrationBuilder.DropTable(
                name: "UnifiDevices");

            migrationBuilder.DropTable(
                name: "UnifiNetworks");

            migrationBuilder.DropTable(
                name: "UnifiConfigs");
        }
    }
}
