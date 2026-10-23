using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class AddDomainIntelRiskTypes : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.AddColumn<string>(
                name: "Application",
                table: "DomainCategoryCache",
                type: "character varying(100)",
                maxLength: 100,
                nullable: true);

            migrationBuilder.AddColumn<string>(
                name: "RiskTypesJson",
                table: "DomainCategoryCache",
                type: "text",
                nullable: false,
                defaultValue: "[]");

            // Rows fetched before risk types were read lack the security verdict: re-fetch them
            migrationBuilder.Sql("UPDATE \"DomainCategoryCache\" SET \"ExpiresAt\" = NOW()");
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.DropColumn(
                name: "Application",
                table: "DomainCategoryCache");

            migrationBuilder.DropColumn(
                name: "RiskTypesJson",
                table: "DomainCategoryCache");
        }
    }
}
