using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class TuneDnsQueriesAutovacuumInsertThresholds : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            // Default autovacuum_vacuum_insert_scale_factor (0.2) + threshold (1000) means an
            // insert-triggered autovacuum only fires every ~(1000 + 0.2 * live_tuples) new rows —
            // for DnsQueries at ~2M live rows that's ~400k inserts (~8h+ at prod insert rates)
            // between runs. Since inserted pages aren't marked all-visible until vacuumed, "last
            // 24h" queries (top-domains/top-clients/stats) were forced into heap fetches instead of
            // a true index-only scan on IX_DnsQueries_Timestamp_Covering (measured via EXPLAIN
            // ANALYZE against prod: ~138k heap fetches out of ~517k matching rows, 14040 shared
            // buffer hits). Tightening these thresholds keeps the visibility map current for the
            // hot/recent chunk. Storage parameters set on a hypertable propagate automatically to
            // all its chunks (existing and future) — verified on prod, no per-chunk ALTER needed.
            migrationBuilder.Sql("""
                ALTER TABLE "DnsQueries" SET (
                    autovacuum_vacuum_insert_scale_factor = 0.02,
                    autovacuum_vacuum_insert_threshold = 5000,
                    autovacuum_analyze_scale_factor = 0.02
                );
                """);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.Sql("""
                ALTER TABLE "DnsQueries" RESET (
                    autovacuum_vacuum_insert_scale_factor,
                    autovacuum_vacuum_insert_threshold,
                    autovacuum_analyze_scale_factor
                );
                """);
        }
    }
}
