using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class IdsOpenIncidentIndex : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropIndex(
                name: "IX_IdsIncidents_Key_ResolvedAt",
                table: "IdsIncidents");

            migrationBuilder.CreateIndex(
                name: "IX_IdsIncidents_Open",
                table: "IdsIncidents",
                column: "Severity",
                filter: "\"ResolvedAt\" IS NULL");
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropIndex(
                name: "IX_IdsIncidents_Open",
                table: "IdsIncidents");

            migrationBuilder.CreateIndex(
                name: "IX_IdsIncidents_Key_ResolvedAt",
                table: "IdsIncidents",
                columns: new[] { "Key", "ResolvedAt" });
        }
    }
}
