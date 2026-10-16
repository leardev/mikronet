using System.Collections.Generic;
using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class IdsCustomMutes : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.AddColumn<List<string>>(
                name: "RuleIds",
                table: "IdsSuppressions",
                type: "text[]",
                nullable: false,
                defaultValueSql: "'{}'");

            migrationBuilder.AddColumn<List<string>>(
                name: "Clients",
                table: "IdsSuppressions",
                type: "text[]",
                nullable: false,
                defaultValueSql: "'{}'");

            migrationBuilder.AddColumn<string>(
                name: "Ports",
                table: "IdsSuppressions",
                type: "character varying(200)",
                maxLength: 200,
                nullable: true);

            // Existing mutes keep matching exactly what they matched before
            migrationBuilder.Sql("""
                UPDATE "IdsSuppressions" SET
                    "RuleIds" = CASE WHEN "RuleId" IS NULL THEN '{}' ELSE ARRAY["RuleId"] END,
                    "Clients" = CASE WHEN "Client" IS NULL THEN '{}' ELSE ARRAY["Client"] END,
                    "Ports" = "Port"::text;
                """);

            migrationBuilder.DropColumn(
                name: "Client",
                table: "IdsSuppressions");

            migrationBuilder.DropColumn(
                name: "RuleId",
                table: "IdsSuppressions");

            migrationBuilder.DropColumn(
                name: "Port",
                table: "IdsSuppressions");

            migrationBuilder.AddColumn<string>(
                name: "Name",
                table: "IdsSuppressions",
                type: "character varying(100)",
                maxLength: 100,
                nullable: true);

            migrationBuilder.AddColumn<bool>(
                name: "Enabled",
                table: "IdsSuppressions",
                type: "boolean",
                nullable: false,
                defaultValue: true);

            migrationBuilder.AddColumn<string>(
                name: "SourcePorts",
                table: "IdsSuppressions",
                type: "character varying(200)",
                maxLength: 200,
                nullable: true);

            migrationBuilder.AddColumn<string>(
                name: "Protocol",
                table: "IdsSuppressions",
                type: "character varying(10)",
                maxLength: 10,
                nullable: true);

            migrationBuilder.AddColumn<string>(
                name: "Direction",
                table: "IdsSuppressions",
                type: "character varying(10)",
                maxLength: 10,
                nullable: true);

            migrationBuilder.AddColumn<int>(
                name: "MaxSeverity",
                table: "IdsSuppressions",
                type: "integer",
                nullable: true);

            migrationBuilder.AddColumn<bool>(
                name: "Inbound",
                table: "IdsIncidents",
                type: "boolean",
                nullable: true);

            migrationBuilder.AddColumn<int>(
                name: "SourcePort",
                table: "IdsIncidents",
                type: "integer",
                nullable: true);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.AddColumn<string>(
                name: "RuleId",
                table: "IdsSuppressions",
                type: "character varying(50)",
                maxLength: 50,
                nullable: true);

            migrationBuilder.AddColumn<string>(
                name: "Client",
                table: "IdsSuppressions",
                type: "character varying(45)",
                maxLength: 45,
                nullable: true);

            migrationBuilder.AddColumn<int>(
                name: "Port",
                table: "IdsSuppressions",
                type: "integer",
                nullable: true);

            // Only the first rule and client survive, and only a single destination port
            migrationBuilder.Sql("""
                UPDATE "IdsSuppressions" SET
                    "RuleId" = "RuleIds"[1],
                    "Client" = "Clients"[1],
                    "Port" = CASE WHEN "Ports" ~ '^[0-9]+$' THEN "Ports"::integer END;
                """);

            migrationBuilder.DropColumn(name: "RuleIds", table: "IdsSuppressions");
            migrationBuilder.DropColumn(name: "Clients", table: "IdsSuppressions");
            migrationBuilder.DropColumn(name: "Ports", table: "IdsSuppressions");
            migrationBuilder.DropColumn(name: "Name", table: "IdsSuppressions");
            migrationBuilder.DropColumn(name: "Enabled", table: "IdsSuppressions");
            migrationBuilder.DropColumn(name: "SourcePorts", table: "IdsSuppressions");
            migrationBuilder.DropColumn(name: "Protocol", table: "IdsSuppressions");
            migrationBuilder.DropColumn(name: "Direction", table: "IdsSuppressions");
            migrationBuilder.DropColumn(name: "MaxSeverity", table: "IdsSuppressions");
            migrationBuilder.DropColumn(name: "Inbound", table: "IdsIncidents");
            migrationBuilder.DropColumn(name: "SourcePort", table: "IdsIncidents");
        }
    }
}
