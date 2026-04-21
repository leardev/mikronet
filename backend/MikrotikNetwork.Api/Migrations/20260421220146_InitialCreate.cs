using System;
using Microsoft.EntityFrameworkCore.Migrations;
using Npgsql.EntityFrameworkCore.PostgreSQL.Metadata;

#nullable disable

#pragma warning disable CA1814 // Prefer jagged arrays over multidimensional

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class InitialCreate : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.CreateTable(
                name: "Devices",
                columns: table => new
                {
                    Id = table.Column<Guid>(type: "uuid", nullable: false),
                    Name = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: false),
                    Host = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: false),
                    Port = table.Column<int>(type: "integer", nullable: false),
                    Username = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: false),
                    EncryptedPassword = table.Column<string>(type: "character varying(500)", maxLength: 500, nullable: false),
                    DeviceType = table.Column<string>(type: "character varying(20)", maxLength: 20, nullable: false),
                    Status = table.Column<string>(type: "character varying(20)", maxLength: 20, nullable: false),
                    Model = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: true),
                    FirmwareVersion = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    MacAddress = table.Column<string>(type: "character varying(17)", maxLength: 17, nullable: true),
                    SerialNumber = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    CpuUsage = table.Column<double>(type: "double precision", nullable: true),
                    MemoryUsed = table.Column<long>(type: "bigint", nullable: true),
                    MemoryTotal = table.Column<long>(type: "bigint", nullable: true),
                    UptimeSeconds = table.Column<long>(type: "bigint", nullable: true),
                    CreatedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    LastSeenAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_Devices", x => x.Id);
                });

            migrationBuilder.CreateTable(
                name: "GeoTrafficSummaries",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    BucketTime = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    CountryCode = table.Column<string>(type: "character varying(2)", maxLength: 2, nullable: false),
                    CountryName = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: true),
                    TxBytes = table.Column<long>(type: "bigint", nullable: false),
                    RxBytes = table.Column<long>(type: "bigint", nullable: false),
                    ConnectionCount = table.Column<long>(type: "bigint", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_GeoTrafficSummaries", x => x.Id);
                });

            migrationBuilder.CreateTable(
                name: "MonitoredHosts",
                columns: table => new
                {
                    Id = table.Column<Guid>(type: "uuid", nullable: false),
                    Label = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: false),
                    Host = table.Column<string>(type: "character varying(253)", maxLength: 253, nullable: false),
                    Enabled = table.Column<bool>(type: "boolean", nullable: false),
                    SortOrder = table.Column<int>(type: "integer", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_MonitoredHosts", x => x.Id);
                });

            migrationBuilder.CreateTable(
                name: "ArpEntries",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    DeviceId = table.Column<Guid>(type: "uuid", nullable: false),
                    IpAddress = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: false),
                    MacAddress = table.Column<string>(type: "character varying(17)", maxLength: 17, nullable: false),
                    Interface = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    Hostname = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: true),
                    IsComplete = table.Column<bool>(type: "boolean", nullable: false),
                    LastSeenAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_ArpEntries", x => x.Id);
                    table.ForeignKey(
                        name: "FK_ArpEntries_Devices_DeviceId",
                        column: x => x.DeviceId,
                        principalTable: "Devices",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateTable(
                name: "DeviceMetrics",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    DeviceId = table.Column<Guid>(type: "uuid", nullable: false),
                    Timestamp = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    CpuUsage = table.Column<double>(type: "double precision", nullable: true),
                    MemoryUsed = table.Column<long>(type: "bigint", nullable: true),
                    TxBytes = table.Column<long>(type: "bigint", nullable: true),
                    RxBytes = table.Column<long>(type: "bigint", nullable: true),
                    TxRate = table.Column<double>(type: "double precision", nullable: true),
                    RxRate = table.Column<double>(type: "double precision", nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_DeviceMetrics", x => x.Id);
                    table.ForeignKey(
                        name: "FK_DeviceMetrics_Devices_DeviceId",
                        column: x => x.DeviceId,
                        principalTable: "Devices",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateTable(
                name: "TrafficEntries",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    DeviceId = table.Column<Guid>(type: "uuid", nullable: false),
                    Timestamp = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    Application = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: false),
                    Protocol = table.Column<string>(type: "character varying(10)", maxLength: 10, nullable: false),
                    Port = table.Column<int>(type: "integer", nullable: true),
                    TxBytes = table.Column<long>(type: "bigint", nullable: false),
                    RxBytes = table.Column<long>(type: "bigint", nullable: false),
                    SourceIp = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    DestinationIp = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    DestinationCountry = table.Column<string>(type: "character varying(2)", maxLength: 2, nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_TrafficEntries", x => x.Id);
                    table.ForeignKey(
                        name: "FK_TrafficEntries_Devices_DeviceId",
                        column: x => x.DeviceId,
                        principalTable: "Devices",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateTable(
                name: "WanInfos",
                columns: table => new
                {
                    Id = table.Column<Guid>(type: "uuid", nullable: false),
                    DeviceId = table.Column<Guid>(type: "uuid", nullable: false),
                    IpAddress = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    Gateway = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    Dns1 = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    Dns2 = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    IspName = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: true),
                    Interface = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    UptimeSeconds = table.Column<long>(type: "bigint", nullable: true),
                    UpdatedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_WanInfos", x => x.Id);
                    table.ForeignKey(
                        name: "FK_WanInfos_Devices_DeviceId",
                        column: x => x.DeviceId,
                        principalTable: "Devices",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateTable(
                name: "LatencyMeasurements",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    MonitoredHostId = table.Column<Guid>(type: "uuid", nullable: false),
                    Timestamp = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    LatencyMs = table.Column<double>(type: "double precision", nullable: true),
                    IsTimeout = table.Column<bool>(type: "boolean", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_LatencyMeasurements", x => x.Id);
                    table.ForeignKey(
                        name: "FK_LatencyMeasurements_MonitoredHosts_MonitoredHostId",
                        column: x => x.MonitoredHostId,
                        principalTable: "MonitoredHosts",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.InsertData(
                table: "MonitoredHosts",
                columns: new[] { "Id", "Enabled", "Host", "Label", "SortOrder" },
                values: new object[,]
                {
                    { new Guid("a1000000-0000-0000-0000-000000000001"), true, "8.8.8.8", "Google", 1 },
                    { new Guid("a1000000-0000-0000-0000-000000000002"), true, "1.1.1.1", "Cloudflare", 2 },
                    { new Guid("a1000000-0000-0000-0000-000000000003"), true, "facebook.com", "Facebook", 3 }
                });

            migrationBuilder.CreateIndex(
                name: "IX_ArpEntries_DeviceId_MacAddress",
                table: "ArpEntries",
                columns: new[] { "DeviceId", "MacAddress" });

            migrationBuilder.CreateIndex(
                name: "IX_DeviceMetrics_DeviceId_Timestamp",
                table: "DeviceMetrics",
                columns: new[] { "DeviceId", "Timestamp" });

            migrationBuilder.CreateIndex(
                name: "IX_Devices_Host",
                table: "Devices",
                column: "Host",
                unique: true);

            migrationBuilder.CreateIndex(
                name: "IX_GeoTrafficSummaries_BucketTime_CountryCode",
                table: "GeoTrafficSummaries",
                columns: new[] { "BucketTime", "CountryCode" },
                unique: true);

            migrationBuilder.CreateIndex(
                name: "IX_LatencyMeasurements_MonitoredHostId_Timestamp",
                table: "LatencyMeasurements",
                columns: new[] { "MonitoredHostId", "Timestamp" });

            migrationBuilder.CreateIndex(
                name: "IX_MonitoredHosts_Host",
                table: "MonitoredHosts",
                column: "Host",
                unique: true);

            migrationBuilder.CreateIndex(
                name: "IX_TrafficEntries_Application",
                table: "TrafficEntries",
                column: "Application");

            migrationBuilder.CreateIndex(
                name: "IX_TrafficEntries_DestinationCountry",
                table: "TrafficEntries",
                column: "DestinationCountry");

            migrationBuilder.CreateIndex(
                name: "IX_TrafficEntries_DeviceId_Timestamp",
                table: "TrafficEntries",
                columns: new[] { "DeviceId", "Timestamp" });

            migrationBuilder.CreateIndex(
                name: "IX_WanInfos_DeviceId",
                table: "WanInfos",
                column: "DeviceId",
                unique: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropTable(
                name: "ArpEntries");

            migrationBuilder.DropTable(
                name: "DeviceMetrics");

            migrationBuilder.DropTable(
                name: "GeoTrafficSummaries");

            migrationBuilder.DropTable(
                name: "LatencyMeasurements");

            migrationBuilder.DropTable(
                name: "TrafficEntries");

            migrationBuilder.DropTable(
                name: "WanInfos");

            migrationBuilder.DropTable(
                name: "MonitoredHosts");

            migrationBuilder.DropTable(
                name: "Devices");
        }
    }
}
