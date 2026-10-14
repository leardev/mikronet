using Microsoft.EntityFrameworkCore;
using Microsoft.EntityFrameworkCore.ChangeTracking;
using Microsoft.EntityFrameworkCore.ValueGeneration;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Data;

public class AppDbContext : DbContext
{
    public AppDbContext(DbContextOptions<AppDbContext> options) : base(options) { }

    // SQLite (used only by the test suite) has no native auto-increment support for an integer
    // column that's part of a composite primary key (unlike Postgres identity columns, which work
    // fine with TrafficEntry/DnsQuery/DeviceMetric/LatencyMeasurement's composite (Id, Timestamp)
    // key). This client-side generator fills that gap for SQLite only; Postgres always uses its
    // own DB-generated identity value and ignores this.
    private sealed class SequentialLongValueGenerator : ValueGenerator<long>
    {
        private static long _next;
        public override long Next(EntityEntry entry) => System.Threading.Interlocked.Increment(ref _next);
        public override bool GeneratesTemporaryValues => false;
    }

    public DbSet<Device> Devices => Set<Device>();
    public DbSet<DeviceMetric> DeviceMetrics => Set<DeviceMetric>();
    public DbSet<MonitoredHost> MonitoredHosts => Set<MonitoredHost>();
    public DbSet<LatencyMeasurement> LatencyMeasurements => Set<LatencyMeasurement>();
    public DbSet<ArpEntry> ArpEntries => Set<ArpEntry>();
    public DbSet<TrafficEntry> TrafficEntries => Set<TrafficEntry>();
    public DbSet<GeoTrafficSummary> GeoTrafficSummaries => Set<GeoTrafficSummary>();
    public DbSet<WanInfo> WanInfos => Set<WanInfo>();
    public DbSet<Client> Clients => Set<Client>();
    public DbSet<ClientSession> ClientSessions => Set<ClientSession>();
    public DbSet<UnifiConfig> UnifiConfigs => Set<UnifiConfig>();
    public DbSet<UnifiDevice> UnifiDevices => Set<UnifiDevice>();
    public DbSet<UnifiClient> UnifiClients => Set<UnifiClient>();
    public DbSet<UnifiNetwork> UnifiNetworks => Set<UnifiNetwork>();
    public DbSet<UnifiWifiBroadcast> UnifiWifiBroadcasts => Set<UnifiWifiBroadcast>();
    public DbSet<AppSetting> AppSettings => Set<AppSetting>();
    public DbSet<AlertRule> AlertRules => Set<AlertRule>();
    public DbSet<AlertNotification> AlertNotifications => Set<AlertNotification>();
    public DbSet<WatchdogTarget> WatchdogTargets => Set<WatchdogTarget>();
    public DbSet<WatchdogCheck> WatchdogChecks => Set<WatchdogCheck>();
    public DbSet<WatchdogEvent> WatchdogEvents => Set<WatchdogEvent>();
    public DbSet<AuditLogEntry> AuditLogEntries => Set<AuditLogEntry>();
    public DbSet<FirmwareRelease> FirmwareReleases => Set<FirmwareRelease>();
    public DbSet<TopologyLink> TopologyLinks => Set<TopologyLink>();
    public DbSet<BridgeHostEntry> BridgeHostEntries => Set<BridgeHostEntry>();
    public DbSet<DeviceVlan> DeviceVlans => Set<DeviceVlan>();
    public DbSet<DashboardLayout> DashboardLayouts => Set<DashboardLayout>();
    public DbSet<DnsQuery> DnsQueries => Set<DnsQuery>();
    public DbSet<CloudflareConfig> CloudflareConfigs => Set<CloudflareConfig>();
    public DbSet<DomainCategoryCache> DomainCategoryCache => Set<DomainCategoryCache>();
    public DbSet<IconCacheEntry> IconCacheEntries => Set<IconCacheEntry>();
    public DbSet<NetworkReport> NetworkReports => Set<NetworkReport>();
    public DbSet<IdsIncident> IdsIncidents => Set<IdsIncident>();
    public DbSet<IdsSuppression> IdsSuppressions => Set<IdsSuppression>();

    protected override void OnModelCreating(ModelBuilder modelBuilder)
    {
        var isSqlite = Database.ProviderName == "Microsoft.EntityFrameworkCore.Sqlite";

        // Device
        modelBuilder.Entity<Device>(e =>
        {
            e.HasKey(d => d.Id);
            e.HasIndex(d => d.Host).IsUnique();
            e.Property(d => d.DeviceType).HasConversion<string>().HasMaxLength(20);
            e.Property(d => d.Status).HasConversion<string>().HasMaxLength(20);
        });

        // DeviceMetric
        modelBuilder.Entity<DeviceMetric>(e =>
        {
            // Composite key (Id, Timestamp) — required by TimescaleDB: a hypertable's unique
            // indexes/PK must include the partitioning column (Timestamp). EF Core disables
            // value-generation by convention for properties in a composite key, so it must be
            // re-enabled explicitly to keep Id as an auto-incrementing identity column.
            e.HasKey(m => new { m.Id, m.Timestamp });
            e.Property(m => m.Id).ValueGeneratedOnAdd();
            if (isSqlite) e.Property(m => m.Id).HasValueGenerator<SequentialLongValueGenerator>();
            e.HasIndex(m => new { m.DeviceId, m.Timestamp });
            e.HasOne(m => m.Device).WithMany(d => d.Metrics).HasForeignKey(m => m.DeviceId).OnDelete(DeleteBehavior.Cascade);
        });

        // MonitoredHost
        modelBuilder.Entity<MonitoredHost>(e =>
        {
            e.HasKey(h => h.Id);
            e.HasIndex(h => h.Host).IsUnique();
        });

        // LatencyMeasurement
        modelBuilder.Entity<LatencyMeasurement>(e =>
        {
            // Composite key (Id, Timestamp) — required by TimescaleDB: a hypertable's unique
            // indexes/PK must include the partitioning column (Timestamp). EF Core disables
            // value-generation by convention for properties in a composite key, so it must be
            // re-enabled explicitly to keep Id as an auto-incrementing identity column.
            e.HasKey(l => new { l.Id, l.Timestamp });
            e.Property(l => l.Id).ValueGeneratedOnAdd();
            if (isSqlite) e.Property(l => l.Id).HasValueGenerator<SequentialLongValueGenerator>();
            e.HasIndex(l => new { l.MonitoredHostId, l.Timestamp });
            e.HasOne(l => l.MonitoredHost).WithMany().HasForeignKey(l => l.MonitoredHostId).OnDelete(DeleteBehavior.Cascade);
        });

        // ArpEntry
        modelBuilder.Entity<ArpEntry>(e =>
        {
            e.HasKey(a => a.Id);
            e.HasIndex(a => new { a.DeviceId, a.MacAddress });
            e.HasOne(a => a.Device).WithMany(d => d.ArpEntries).HasForeignKey(a => a.DeviceId).OnDelete(DeleteBehavior.Cascade);
        });

        // TrafficEntry
        modelBuilder.Entity<TrafficEntry>(e =>
        {
            // Composite key (Id, Timestamp) — required by TimescaleDB: a hypertable's unique
            // indexes/PK must include the partitioning column (Timestamp). EF Core disables
            // value-generation by convention for properties in a composite key, so it must be
            // re-enabled explicitly to keep Id as an auto-incrementing identity column.
            e.HasKey(t => new { t.Id, t.Timestamp });
            e.Property(t => t.Id).ValueGeneratedOnAdd();
            if (isSqlite) e.Property(t => t.Id).HasValueGenerator<SequentialLongValueGenerator>();
            e.HasIndex(t => new { t.DeviceId, t.Timestamp });
            // Plain (unfiltered) time-range index — used by the few queries that don't filter on
            // IsRouterOriginated (e.g. per-client traffic lookups, retention purges).
            e.HasIndex(t => t.Timestamp, "IX_TrafficEntries_Timestamp");
            e.HasIndex(t => t.Application);
            e.HasIndex(t => t.SourceMac);
            e.HasIndex(t => t.DestinationCountry);
            // Covering index for the startup "unresolved application" reclassification scan
            // in Program.cs (WHERE Port IS NOT NULL AND Application = Protocol || '/' || Port).
            // Without this, Postgres does a full sequential scan of TrafficEntries, which
            // times out once the table reaches tens of millions of rows.
            e.HasIndex(t => new { t.Port, t.Protocol, t.Application })
                .HasFilter("\"Port\" IS NOT NULL")
                .HasDatabaseName("IX_TrafficEntries_Port_Protocol_Application");
            // Wide covering index for the near-universal "Timestamp >= since AND IsRouterOriginated = false"
            // filter used by every traffic aggregation endpoint (by application, by destination, by client,
            // geo, search). Including every column those queries GROUP BY / SUM lets Postgres satisfy them
            // with an index-only scan instead of a range scan followed by a random heap fetch per row — the
            // latter is what made large-table queries like /api/v1/traffic/applications slow. Supersedes the
            // narrower (Timestamp, Application) / (Timestamp, DestinationCountry) partial indexes previously
            // added, which are now redundant subsets of this one.
            e.HasIndex(t => t.Timestamp, "IX_TrafficEntries_Timestamp_Covering")
                .HasFilter("\"IsRouterOriginated\" = false")
                .IncludeProperties(t => new
                {
                    t.DeviceId,
                    t.Application,
                    t.Protocol,
                    t.Port,
                    t.TxBytes,
                    t.RxBytes,
                    t.SourceIp,
                    t.SourceMac,
                    t.DestinationIp,
                    t.DestinationDomain,
                    t.DestinationAsn,
                    t.DestinationCountry
                });
            e.HasOne(t => t.Device).WithMany().HasForeignKey(t => t.DeviceId).OnDelete(DeleteBehavior.Cascade);
        });

        // GeoTrafficSummary
        modelBuilder.Entity<GeoTrafficSummary>(e =>
        {
            e.HasKey(g => g.Id);
            e.HasIndex(g => new { g.BucketTime, g.CountryCode }).IsUnique();
        });

        // WanInfo
        modelBuilder.Entity<WanInfo>(e =>
        {
            e.HasKey(w => w.Id);
            e.HasIndex(w => w.DeviceId).IsUnique();
            e.HasOne(w => w.Device).WithMany().HasForeignKey(w => w.DeviceId).OnDelete(DeleteBehavior.Cascade);
        });

        // Client (unified)
        modelBuilder.Entity<Client>(e =>
        {
            e.HasKey(c => c.Id);
            e.HasIndex(c => c.MacAddress).IsUnique();
            e.HasIndex(c => c.IpAddress);
        });

        // ClientSession (connect/disconnect events)
        modelBuilder.Entity<ClientSession>(e =>
        {
            e.HasKey(s => s.Id);
            e.HasIndex(s => new { s.ClientId, s.ConnectedAt });
            e.HasOne(s => s.Client).WithMany().HasForeignKey(s => s.ClientId).OnDelete(DeleteBehavior.Cascade);
        });

        // UnifiConfig
        modelBuilder.Entity<UnifiConfig>(e =>
        {
            e.HasKey(c => c.Id);
        });

        // UnifiDevice
        modelBuilder.Entity<UnifiDevice>(e =>
        {
            e.HasKey(d => d.Id);
            e.HasIndex(d => new { d.UnifiConfigId, d.Mac }).IsUnique();
            e.HasOne(d => d.UnifiConfig).WithMany().HasForeignKey(d => d.UnifiConfigId).OnDelete(DeleteBehavior.Cascade);
        });

        // UnifiClient
        modelBuilder.Entity<UnifiClient>(e =>
        {
            e.HasKey(c => c.Id);
            e.HasIndex(c => new { c.UnifiConfigId, c.Mac }).IsUnique();
            e.HasOne(c => c.UnifiConfig).WithMany().HasForeignKey(c => c.UnifiConfigId).OnDelete(DeleteBehavior.Cascade);
        });

        // UnifiNetwork
        modelBuilder.Entity<UnifiNetwork>(e =>
        {
            e.HasKey(n => n.Id);
            e.HasIndex(n => new { n.UnifiConfigId, n.Name }).IsUnique();
            e.HasOne(n => n.UnifiConfig).WithMany().HasForeignKey(n => n.UnifiConfigId).OnDelete(DeleteBehavior.Cascade);
        });

        // AppSetting
        modelBuilder.Entity<AppSetting>(e =>
        {
            e.HasKey(s => s.Key);
        });

        // AlertRule
        modelBuilder.Entity<AlertRule>(e =>
        {
            e.HasKey(a => a.Id);
            e.Property(a => a.EventType).HasConversion<string>().HasMaxLength(30);
            e.Property(a => a.Channel).HasConversion<string>().HasMaxLength(20);
        });

        // AlertNotification
        modelBuilder.Entity<AlertNotification>(e =>
        {
            e.HasKey(n => n.Id);
            e.HasIndex(n => n.CreatedAt);
            e.Property(n => n.EventType).HasConversion<string>().HasMaxLength(30);
            e.Property(n => n.Channel).HasConversion<string>().HasMaxLength(20);
            e.HasOne(n => n.AlertRule).WithMany().HasForeignKey(n => n.AlertRuleId).OnDelete(DeleteBehavior.SetNull);
        });

        // WatchdogTarget
        modelBuilder.Entity<WatchdogTarget>(e =>
        {
            e.HasKey(t => t.Id);
            e.HasIndex(t => new { t.Hostname, t.CheckType }).IsUnique();
            e.Property(t => t.CheckType).HasConversion<string>().HasMaxLength(20);
        });

        // WatchdogCheck
        modelBuilder.Entity<WatchdogCheck>(e =>
        {
            e.HasKey(c => c.Id);
            e.HasIndex(c => new { c.WatchdogTargetId, c.Timestamp });
            e.HasOne(c => c.WatchdogTarget).WithMany().HasForeignKey(c => c.WatchdogTargetId).OnDelete(DeleteBehavior.Cascade);
        });

        // WatchdogEvent
        modelBuilder.Entity<WatchdogEvent>(e =>
        {
            e.HasKey(v => v.Id);
            e.HasIndex(v => v.Timestamp);
            e.HasIndex(v => new { v.WatchdogTargetId, v.Timestamp });
            e.Property(v => v.CheckType).HasConversion<string>().HasMaxLength(20);
            e.Property(v => v.Kind).HasConversion<string>().HasMaxLength(30);
            e.HasOne(v => v.WatchdogTarget).WithMany().HasForeignKey(v => v.WatchdogTargetId).OnDelete(DeleteBehavior.Cascade);
        });

        // AuditLogEntry
        modelBuilder.Entity<AuditLogEntry>(e =>
        {
            e.HasKey(a => a.Id);
            e.HasIndex(a => a.Timestamp);
            e.HasIndex(a => a.EntityType);
        });

        // FirmwareRelease
        modelBuilder.Entity<FirmwareRelease>(e =>
        {
            e.HasKey(f => f.Id);
            e.HasIndex(f => new { f.Channel, f.Version }).IsUnique();
        });

        // TopologyLink
        modelBuilder.Entity<TopologyLink>(e =>
        {
            e.HasKey(t => t.Id);
            e.HasIndex(t => t.DeviceId);
            e.HasOne(t => t.Device).WithMany().HasForeignKey(t => t.DeviceId).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<BridgeHostEntry>(e =>
        {
            e.HasKey(b => b.Id);
            e.HasIndex(b => b.DeviceId);
            e.HasIndex(b => b.MacAddress);
            e.HasOne(b => b.Device).WithMany().HasForeignKey(b => b.DeviceId).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<DeviceVlan>(e =>
        {
            e.HasKey(v => v.Id);
            e.HasIndex(v => v.DeviceId);
            e.HasOne(v => v.Device).WithMany().HasForeignKey(v => v.DeviceId).OnDelete(DeleteBehavior.Cascade);
        });

        // DashboardLayout
        modelBuilder.Entity<DashboardLayout>(e =>
        {
            e.HasKey(d => d.Id);
            e.HasIndex(d => d.Username).IsUnique();
        });

        // DnsQuery
        modelBuilder.Entity<DnsQuery>(e =>
        {
            // Composite key (Id, Timestamp) — required by TimescaleDB: a hypertable's unique
            // indexes/PK must include the partitioning column (Timestamp). EF Core disables
            // value-generation by convention for properties in a composite key, so it must be
            // re-enabled explicitly to keep Id as an auto-incrementing identity column.
            e.HasKey(q => new { q.Id, q.Timestamp });
            e.Property(q => q.Id).ValueGeneratedOnAdd();
            if (isSqlite) e.Property(q => q.Id).HasValueGenerator<SequentialLongValueGenerator>();
            e.HasIndex(q => q.Timestamp, "IX_DnsQueries_Timestamp");
            e.HasIndex(q => q.ClientIp);
            e.HasIndex(q => q.Domain);
            // Wide covering index for the near-universal "Timestamp >= since" filter used by
            // /api/v1/dns/stats, /top-domains, and /top-clients. Including ClientIp and Domain
            // lets Postgres satisfy the COUNT(DISTINCT ...) / GroupBy + distinct-count aggregates
            // with an index-only scan instead of a range scan followed by a random heap fetch per
            // row for every matching DNS query — the latter is what made those endpoints slow on
            // large tables. Supersedes the narrower (Timestamp, Domain) / (Timestamp, ClientIp)
            // composite indexes previously added, which are now redundant subsets of this one.
            e.HasIndex(q => q.Timestamp, "IX_DnsQueries_Timestamp_Covering")
                .IncludeProperties(q => new { q.ClientIp, q.Domain });
        });

        modelBuilder.Entity<IdsIncident>(e =>
        {
            e.HasKey(i => i.Id);
            // Stored as int so "severity >= warning" stays a plain range filter
            e.HasIndex(i => i.LastSeenAt);
            e.HasIndex(i => i.FirstSeenAt);
            // Open incidents are a tiny slice of the table: startup load and the summary's open counts
            e.HasIndex(i => i.Severity, "IX_IdsIncidents_Open").HasFilter("\"ResolvedAt\" IS NULL");
            e.HasIndex(i => i.RuleId);
            e.HasIndex(i => i.ClientKey);
        });

        modelBuilder.Entity<IdsSuppression>(e =>
        {
            e.HasKey(s => s.Id);
        });

        modelBuilder.Entity<DomainCategoryCache>(e =>
        {
            e.HasKey(c => c.Id);
            e.HasIndex(c => c.Domain).IsUnique();
            e.HasIndex(c => c.ExpiresAt);
        });

        modelBuilder.Entity<IconCacheEntry>(e =>
        {
            e.HasKey(c => c.Id);
            e.HasIndex(c => c.CacheKey).IsUnique();
            e.HasIndex(c => c.ExpiresAt);
        });

        modelBuilder.Entity<CloudflareConfig>(e =>
        {
            e.HasKey(c => c.Id);
        });

        modelBuilder.Entity<NetworkReport>(e =>
        {
            e.HasKey(r => r.Id);
            e.HasIndex(r => new { r.DeviceId, r.PeriodStart });
            e.HasOne(r => r.Device).WithMany().HasForeignKey(r => r.DeviceId).OnDelete(DeleteBehavior.Cascade);
        });

        // Seed default app settings
        modelBuilder.Entity<AppSetting>().HasData(
            new AppSetting { Key = "traffic.dnsEnrichment", Value = "true" },
            new AppSetting { Key = "retention.deviceMetrics.days", Value = "30" },
            new AppSetting { Key = "retention.latency.days", Value = "30" },
            new AppSetting { Key = "retention.traffic.days", Value = "14" },
            new AppSetting { Key = "retention.geoTraffic.days", Value = "30" },
            new AppSetting { Key = "retention.arpEntries.days", Value = "7" },
            new AppSetting { Key = "retention.dnsQueries.days", Value = "30" }
        );

        // Seed default monitored hosts
        modelBuilder.Entity<MonitoredHost>().HasData(
            new MonitoredHost { Id = Guid.Parse("a1000000-0000-0000-0000-000000000001"), Label = "Google", Host = "8.8.8.8", SortOrder = 1 },
            new MonitoredHost { Id = Guid.Parse("a1000000-0000-0000-0000-000000000002"), Label = "Cloudflare", Host = "1.1.1.1", SortOrder = 2 },
            new MonitoredHost { Id = Guid.Parse("a1000000-0000-0000-0000-000000000003"), Label = "Facebook", Host = "facebook.com", SortOrder = 3 }
        );
    }
}
