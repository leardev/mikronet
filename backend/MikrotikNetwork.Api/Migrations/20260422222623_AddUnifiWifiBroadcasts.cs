using System;
using Microsoft.EntityFrameworkCore.Migrations;
using Npgsql.EntityFrameworkCore.PostgreSQL.Metadata;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddUnifiWifiBroadcasts : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.CreateTable(
                name: "UnifiWifiBroadcasts",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    UnifiConfigId = table.Column<Guid>(type: "uuid", nullable: false),
                    BroadcastId = table.Column<string>(type: "character varying(100)", maxLength: 100, nullable: false),
                    Name = table.Column<string>(type: "character varying(200)", maxLength: 200, nullable: false),
                    Enabled = table.Column<bool>(type: "boolean", nullable: false),
                    HideName = table.Column<bool>(type: "boolean", nullable: false),
                    SecurityType = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    WifiType = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    BroadcastingFrequencies = table.Column<string>(type: "character varying(20)", maxLength: 20, nullable: true),
                    ClientIsolationEnabled = table.Column<bool>(type: "boolean", nullable: false),
                    BroadcastingDeviceFilterType = table.Column<string>(type: "character varying(50)", maxLength: 50, nullable: true),
                    LastUpdatedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_UnifiWifiBroadcasts", x => x.Id);
                    table.ForeignKey(
                        name: "FK_UnifiWifiBroadcasts_UnifiConfigs_UnifiConfigId",
                        column: x => x.UnifiConfigId,
                        principalTable: "UnifiConfigs",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateIndex(
                name: "IX_UnifiWifiBroadcasts_UnifiConfigId",
                table: "UnifiWifiBroadcasts",
                column: "UnifiConfigId");
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropTable(
                name: "UnifiWifiBroadcasts");
        }
    }
}
