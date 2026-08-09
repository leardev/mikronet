using Microsoft.EntityFrameworkCore.Migrations;

#nullable disable

namespace MikrotikNetwork.Api.Migrations
{
    /// <inheritdoc />
    public partial class TuneTrafficEntriesAutovacuumInsertThresholds : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            // Same root cause as TuneDnsQueriesAutovacuumInsertThresholds, but worse here: on
            // TrafficEntries the planner didn't just fall back to heap fetches, it picked the
            // WRONG index entirely — a plain Index Scan on IX_TrafficEntries_Timestamp (heap-
            // fetching every one of ~750k matching rows) instead of an Index Only Scan on the
            // much wider IX_TrafficEntries_Timestamp_Covering, because stale autoanalyze stats
            // (default autovacuum_analyze_scale_factor=0.1 means autoanalyze only fires every
            // ~10% of live rows — ~280k+ rows here) under-estimated the covering index's benefit.
            // Verified on prod: after ALTER + VACUUM (ANALYZE), the plan flipped to Index Only
            // Scan with Heap Fetches dropping to near-zero. Same hypertable chunk-propagation
            // behavior as DnsQueries applies (verified via pg_class.reloptions).
            migrationBuilder.Sql("""
                ALTER TABLE "TrafficEntries" SET (
                    autovacuum_vacuum_insert_scale_factor = 0.02,
                    autovacuum_vacuum_insert_threshold = 5000,
                    autovacuum_analyze_scale_factor = 0.01,
                    autovacuum_analyze_threshold = 5000
                );
                """);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder)
        {
            migrationBuilder.Sql("""
                ALTER TABLE "TrafficEntries" RESET (
                    autovacuum_vacuum_insert_scale_factor,
                    autovacuum_vacuum_insert_threshold,
                    autovacuum_analyze_scale_factor,
                    autovacuum_analyze_threshold
                );
                """);
        }
    }
}
