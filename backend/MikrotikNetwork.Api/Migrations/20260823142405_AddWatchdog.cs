using System;
using Microsoft.EntityFrameworkCore.Migrations;
using Npgsql.EntityFrameworkCore.PostgreSQL.Metadata;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddWatchdog : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.CreateTable(
                name: "WatchdogTargets",
                columns: table => new
                {
                    Id = table.Column<Guid>(type: "uuid", nullable: false),
                    Label = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: false),
                    Hostname = table.Column<string>(type: "character varying(253)", maxLength: 253, nullable: false),
                    CheckType = table.Column<string>(type: "character varying(20)", maxLength: 20, nullable: false),
                    CheckIntervalSeconds = table.Column<int>(type: "integer", nullable: false),
                    Enabled = table.Column<bool>(type: "boolean", nullable: false),
                    SortOrder = table.Column<int>(type: "integer", nullable: false),
                    LatencyWindowMinutes = table.Column<int>(type: "integer", nullable: false),
                    LatencyChangePercent = table.Column<double>(type: "double precision", nullable: false),
                    LastValue = table.Column<string>(type: "character varying(2000)", maxLength: 2000, nullable: true),
                    LastLatencyMs = table.Column<double>(type: "double precision", nullable: true),
                    LastSuccess = table.Column<bool>(type: "boolean", nullable: false),
                    LastError = table.Column<string>(type: "character varying(500)", maxLength: 500, nullable: true),
                    LastCheckedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true),
                    LastChangedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_WatchdogTargets", x => x.Id);
                });

            migrationBuilder.CreateTable(
                name: "WatchdogChecks",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    WatchdogTargetId = table.Column<Guid>(type: "uuid", nullable: false),
                    Timestamp = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    Success = table.Column<bool>(type: "boolean", nullable: false),
                    LatencyMs = table.Column<double>(type: "double precision", nullable: true),
                    Value = table.Column<string>(type: "character varying(2000)", maxLength: 2000, nullable: true),
                    Error = table.Column<string>(type: "character varying(500)", maxLength: 500, nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_WatchdogChecks", x => x.Id);
                    table.ForeignKey(
                        name: "FK_WatchdogChecks_WatchdogTargets_WatchdogTargetId",
                        column: x => x.WatchdogTargetId,
                        principalTable: "WatchdogTargets",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateTable(
                name: "WatchdogEvents",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    WatchdogTargetId = table.Column<Guid>(type: "uuid", nullable: false),
                    Timestamp = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    CheckType = table.Column<string>(type: "character varying(20)", maxLength: 20, nullable: false),
                    Kind = table.Column<string>(type: "character varying(30)", maxLength: 30, nullable: false),
                    PreviousValue = table.Column<string>(type: "character varying(2000)", maxLength: 2000, nullable: true),
                    CurrentValue = table.Column<string>(type: "character varying(2000)", maxLength: 2000, nullable: true),
                    Message = table.Column<string>(type: "character varying(500)", maxLength: 500, nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_WatchdogEvents", x => x.Id);
                    table.ForeignKey(
                        name: "FK_WatchdogEvents_WatchdogTargets_WatchdogTargetId",
                        column: x => x.WatchdogTargetId,
                        principalTable: "WatchdogTargets",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateIndex(
                name: "IX_WatchdogChecks_WatchdogTargetId_Timestamp",
                table: "WatchdogChecks",
                columns: new[] { "WatchdogTargetId", "Timestamp" });

            migrationBuilder.CreateIndex(
                name: "IX_WatchdogEvents_Timestamp",
                table: "WatchdogEvents",
                column: "Timestamp");

            migrationBuilder.CreateIndex(
                name: "IX_WatchdogEvents_WatchdogTargetId_Timestamp",
                table: "WatchdogEvents",
                columns: new[] { "WatchdogTargetId", "Timestamp" });

            migrationBuilder.CreateIndex(
                name: "IX_WatchdogTargets_Hostname_CheckType",
                table: "WatchdogTargets",
                columns: new[] { "Hostname", "CheckType" },
                unique: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropTable(
                name: "WatchdogChecks");

            migrationBuilder.DropTable(
                name: "WatchdogEvents");

            migrationBuilder.DropTable(
                name: "WatchdogTargets");
        }
    }
}
