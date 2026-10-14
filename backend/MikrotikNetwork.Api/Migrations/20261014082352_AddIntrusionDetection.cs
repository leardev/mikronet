using System;
using Microsoft.EntityFrameworkCore.Migrations;
using Npgsql.EntityFrameworkCore.PostgreSQL.Metadata;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddIntrusionDetection : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.CreateTable(
                name: "IdsIncidents",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    Key = table.Column<string>(type: "character varying(300)", maxLength: 300, nullable: false),
                    RuleId = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: false),
                    Severity = table.Column<int>(type: "integer", nullable: false),
                    Title = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: false),
                    Detail = table.Column<string>(type: "character varying(1000)", maxLength: 1000, nullable: false),
                    DeviceId = table.Column<Guid>(type: "uuid", nullable: true),
                    ClientKey = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    ClientIp = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    ClientMac = table.Column<string>(type: "character varying(17)", maxLength: 17, nullable: true),
                    PeerIp = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    PeerDomain = table.Column<string>(type: "character varying(255)", maxLength: 255, nullable: true),
                    Port = table.Column<int>(type: "integer", nullable: true),
                    Protocol = table.Column<string>(type: "character varying(10)", maxLength: 10, nullable: true),
                    FirstSeenAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    LastSeenAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    ResolvedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true),
                    HitCount = table.Column<int>(type: "integer", nullable: false),
                    PeakMetric = table.Column<double>(type: "double precision", nullable: true),
                    EvidenceJson = table.Column<string>(type: "text", nullable: true),
                    AcknowledgedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true),
                    AcknowledgedBy = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_IdsIncidents", x => x.Id);
                });

            migrationBuilder.CreateTable(
                name: "IdsSuppressions",
                columns: table => new
                {
                    Id = table.Column<Guid>(type: "uuid", nullable: false),
                    RuleId = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    Client = table.Column<string>(type: "character varying(45)", maxLength: 45, nullable: true),
                    Peer = table.Column<string>(type: "character varying(255)", maxLength: 255, nullable: true),
                    Port = table.Column<int>(type: "integer", nullable: true),
                    Reason = table.Column<string>(type: "character varying(500)", maxLength: 500, nullable: true),
                    CreatedBy = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: true),
                    CreatedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    ExpiresAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_IdsSuppressions", x => x.Id);
                });

            migrationBuilder.CreateIndex(
                name: "IX_IdsIncidents_ClientKey",
                table: "IdsIncidents",
                column: "ClientKey");

            migrationBuilder.CreateIndex(
                name: "IX_IdsIncidents_FirstSeenAt",
                table: "IdsIncidents",
                column: "FirstSeenAt");

            migrationBuilder.CreateIndex(
                name: "IX_IdsIncidents_Key_ResolvedAt",
                table: "IdsIncidents",
                columns: new[] { "Key", "ResolvedAt" });

            migrationBuilder.CreateIndex(
                name: "IX_IdsIncidents_LastSeenAt",
                table: "IdsIncidents",
                column: "LastSeenAt");

            migrationBuilder.CreateIndex(
                name: "IX_IdsIncidents_RuleId",
                table: "IdsIncidents",
                column: "RuleId");
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropTable(
                name: "IdsIncidents");

            migrationBuilder.DropTable(
                name: "IdsSuppressions");
        }
    }
}
