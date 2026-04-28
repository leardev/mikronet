using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class RemoveSwitchOs : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            // Migrate any SwitchOS devices to RouterOsSwitch (closest equivalent)
            migrationBuilder.Sql("""
                UPDATE "Devices"
                SET "DeviceType" = 'RouterOsSwitch'
                WHERE "DeviceType" IN ('SwitchOsSwitch', 'SwitchOsLite');
                """);
            migrationBuilder.Sql("""
                UPDATE "UnifiDevices"
                SET "DeviceType" = 'RouterOsSwitch'
                WHERE "DeviceType" IN ('SwitchOsSwitch', 'SwitchOsLite');
                """);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            // No way to restore original SwOS types — down migration is a no-op
        }
    }
}
