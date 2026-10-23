using Microsoft.Data.Sqlite;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Logging.Abstractions;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;
using MikrotikNetwork.Api.Services.Ids;
using Moq;

namespace MikrotikNetwork.Tests.Services;

public sealed class IdsServiceTests : IDisposable
{
    private readonly SqliteConnection _connection;
    private readonly ServiceProvider _provider;
    private readonly IdsService _service;

    public IdsServiceTests()
    {
        _connection = new SqliteConnection("DataSource=:memory:");
        _connection.Open();
        var services = new ServiceCollection();
        services.AddScoped(_ => new AppDbContext(new DbContextOptionsBuilder<AppDbContext>().UseSqlite(_connection).Options));
        _provider = services.BuildServiceProvider();
        using (var scope = _provider.CreateScope())
            scope.ServiceProvider.GetRequiredService<AppDbContext>().Database.EnsureCreated();

        var scopeFactory = _provider.GetRequiredService<IServiceScopeFactory>();
        var hub = MockHub.Create();
        var alerts = new AlertService(scopeFactory, Mock.Of<IHttpClientFactory>(), hub, NullLogger<AlertService>.Instance);
        _service = new IdsService(scopeFactory, alerts, hub, NoThreatIntel.Instance, NullLogger<IdsService>.Instance);
    }

    public void Dispose()
    {
        _provider.Dispose();
        _connection.Dispose();
    }

    private AppDbContext Db() => _provider.CreateScope().ServiceProvider.GetRequiredService<AppDbContext>();

    private static IdsFinding Finding(string key = "scan|AA|8.8.8.8", IdsSeverity severity = IdsSeverity.Warning, double? metric = 10, string note = "a") =>
        new(key, IdsRuleCatalog.PortScan, severity, "Possible port scan", $"touched {metric} ports")
        {
            ClientKey = "AA:BB:CC:00:00:01",
            ClientIp = "192.168.1.10",
            PeerIp = "8.8.8.8",
            Metric = metric,
            Evidence = [new IdsEvidence(DateTime.UtcNow, Note: note)],
        };

    [Fact]
    public async Task Report_ThenFlush_InsertsOneIncident()
    {
        _service.Report([Finding()], DateTime.UtcNow);
        await _service.FlushAsync(CancellationToken.None);

        var incident = Assert.Single(await Db().IdsIncidents.ToListAsync());
        Assert.Equal(IdsRuleCatalog.PortScan, incident.RuleId);
        Assert.Equal("AA:BB:CC:00:00:01", incident.ClientKey);
        Assert.Null(incident.ResolvedAt);
        Assert.Equal(1, incident.HitCount);
        Assert.Contains("\"note\":\"a\"", incident.EvidenceJson);
    }

    [Fact]
    public async Task RepeatedFindings_FoldIntoOneIncident_KeepingPeakEvidenceAndWorstSeverity()
    {
        var now = DateTime.UtcNow;
        _service.Report([Finding(metric: 10, note: "first")], now);
        await _service.FlushAsync(CancellationToken.None);
        _service.Report([Finding(metric: 30, note: "peak", severity: IdsSeverity.Critical)], now.AddSeconds(5));
        _service.Report([Finding(metric: 12, note: "later")], now.AddSeconds(10));
        await _service.FlushAsync(CancellationToken.None);

        var incident = Assert.Single(await Db().IdsIncidents.ToListAsync());
        Assert.Equal(3, incident.HitCount);
        Assert.Equal(30, incident.PeakMetric);
        Assert.Equal(IdsSeverity.Critical, incident.Severity);
        Assert.Contains("peak", incident.EvidenceJson);
        Assert.DoesNotContain("later", incident.EvidenceJson);
    }

    [Fact]
    public async Task QuietIncident_IsResolved_AndRecurrenceOpensANewOne()
    {
        var past = DateTime.UtcNow - IdsService.QuietPeriod - TimeSpan.FromMinutes(5);
        _service.Report([Finding()], past);
        await _service.FlushAsync(CancellationToken.None);

        var resolved = Assert.Single(await Db().IdsIncidents.ToListAsync());
        Assert.Equal(past, resolved.ResolvedAt);

        _service.Report([Finding()], DateTime.UtcNow);
        await _service.FlushAsync(CancellationToken.None);

        Assert.Equal(2, await Db().IdsIncidents.CountAsync());
    }

    [Fact]
    public async Task Suppressed_Findings_AreNotRecorded()
    {
        using (var db = Db())
        {
            db.IdsSuppressions.Add(new IdsSuppression { Id = Guid.NewGuid(), RuleIds = [IdsRuleCatalog.PortScan], Clients = ["AA:BB:CC:00:00:01"] });
            await db.SaveChangesAsync();
        }
        await _service.ReloadSuppressionsAsync(CancellationToken.None);

        _service.Report([Finding()], DateTime.UtcNow);
        await _service.FlushAsync(CancellationToken.None);

        Assert.Empty(await Db().IdsIncidents.ToListAsync());
    }

    [Fact]
    public async Task NewSuppression_ResolvesMatchingOpenIncident()
    {
        _service.Report([Finding()], DateTime.UtcNow);
        await _service.FlushAsync(CancellationToken.None);

        using (var db = Db())
        {
            db.IdsSuppressions.Add(new IdsSuppression { Id = Guid.NewGuid(), Peer = "8.8.8.8" });
            await db.SaveChangesAsync();
        }
        await _service.ReloadSuppressionsAsync(CancellationToken.None);
        await _service.FlushAsync(CancellationToken.None);

        Assert.NotNull(Assert.Single(await Db().IdsIncidents.ToListAsync()).ResolvedAt);
    }

    [Fact]
    public async Task LiveOnlyFindings_AreNeverStored()
    {
        _service.Report([Finding() with { Persist = false }], DateTime.UtcNow);
        await _service.FlushAsync(CancellationToken.None);

        Assert.Empty(await Db().IdsIncidents.ToListAsync());
    }

    [Fact]
    public async Task PurgeResolvedOnly_KeepsActiveIncidents()
    {
        _service.Report([Finding(key: "old")], DateTime.UtcNow - IdsService.QuietPeriod - TimeSpan.FromMinutes(1));
        _service.Report([Finding(key: "active")], DateTime.UtcNow);
        await _service.FlushAsync(CancellationToken.None);

        Assert.Equal(1, await _service.PurgeIncidentsAsync(resolvedOnly: true, CancellationToken.None));
        Assert.Equal("active", Assert.Single(await Db().IdsIncidents.ToListAsync()).Key);
    }

    [Fact]
    public async Task PurgeAll_ClearsActiveIncidents_WhichReopenOnTheirNextHit()
    {
        _service.Report([Finding()], DateTime.UtcNow);
        await _service.FlushAsync(CancellationToken.None);

        Assert.Equal(1, await _service.PurgeIncidentsAsync(resolvedOnly: false, CancellationToken.None));
        await _service.FlushAsync(CancellationToken.None);
        Assert.Empty(await Db().IdsIncidents.ToListAsync());

        _service.Report([Finding()], DateTime.UtcNow);
        await _service.FlushAsync(CancellationToken.None);
        Assert.Equal(1, Assert.Single(await Db().IdsIncidents.ToListAsync()).HitCount);
    }

    [Fact]
    public void EvaluateConnections_ReturnsFlaggedFlows_AndPublishesLiveFindings()
    {
        var device = Guid.NewGuid();
        var rows = Enumerable.Range(2000, 20).Select(p => new ActiveConnectionDto(
            $"{device}|192.168.1.10|8.8.4.4|{p}|TCP", device, "router", "TCP", "192.168.1.10", null, null, null, null,
            "8.8.4.4", p, null, null, "HTTPS", null, null, null, null, 60, 0, 60, 0, 0, 1, "syn-sent",
            false, true, 0, true, null, 5)).ToList();

        var flagged = _service.EvaluateConnections(device, rows, DateTime.UtcNow);

        Assert.Equal(20, flagged.Count);
        Assert.Contains(_service.GetLiveFindings(), l => l.Finding.RuleId == IdsRuleCatalog.PortScan);
    }

    [Theory]
    [InlineData(null, "AA:BB:CC:00:00:01", null, null, true)]
    [InlineData(IdsRuleCatalog.PortScan, null, null, null, true)]
    [InlineData(IdsRuleCatalog.HostSweep, null, null, null, false)]
    [InlineData(null, null, "example.com", null, true)]
    [InlineData(null, null, "other.com", null, false)]
    [InlineData(null, "192.168.1.10", null, 443, true)]
    [InlineData(null, "192.168.1.10", null, 80, false)]
    public void Suppression_Matching(string? rule, string? client, string? peer, int? port, bool expected)
    {
        var s = new IdsSuppression { RuleIds = rule != null ? [rule] : [], Clients = client != null ? [client] : [], Peer = peer, Ports = port?.ToString() };
        var f = Finding() with { PeerDomain = "cdn.example.com", Port = 443 };

        Assert.Equal(expected, IdsService.Matches(s, f, DateTime.UtcNow));
    }

    [Theory]
    [InlineData("22,443", true)]
    [InlineData("400-500", true)]
    [InlineData("80, 8000-9000", false)]
    public void Suppression_PortListsAndRanges(string ports, bool expected)
    {
        var s = new IdsSuppression { Ports = ports };

        Assert.Equal(expected, IdsService.Matches(s, Finding() with { Port = 443 }, DateTime.UtcNow));
    }

    [Theory]
    [InlineData(50000, true)]
    [InlineData(1234, false)]
    [InlineData(null, true)]
    public void Suppression_SourcePort_MatchesFindingsWithoutASingleSourcePort(int? sourcePort, bool expected)
    {
        var s = new IdsSuppression { SourcePorts = "49152-65535" };

        Assert.Equal(expected, IdsService.Matches(s, Finding() with { SourcePort = sourcePort }, DateTime.UtcNow));
    }

    [Theory]
    [InlineData("TCP", null, "TCP", false, true)]
    [InlineData("UDP", null, "TCP", false, false)]
    [InlineData(null, "outbound", "TCP", false, true)]
    [InlineData(null, "inbound", "TCP", false, false)]
    [InlineData(null, "inbound", "TCP", true, true)]
    [InlineData(null, "outbound", "TCP", null, false)]
    public void Suppression_ProtocolAndDirection(string? protocol, string? direction, string findingProtocol, bool? inbound, bool expected)
    {
        var s = new IdsSuppression { Protocol = protocol, Direction = direction };

        Assert.Equal(expected, IdsService.Matches(s, Finding() with { Protocol = findingProtocol, Inbound = inbound }, DateTime.UtcNow));
    }

    [Theory]
    [InlineData(IdsSeverity.Info, true)]
    [InlineData(IdsSeverity.Warning, true)]
    [InlineData(IdsSeverity.Critical, false)]
    public void Suppression_MaxSeverity_LetsWorseFindingsThrough(IdsSeverity severity, bool expected)
    {
        var s = new IdsSuppression { RuleIds = [IdsRuleCatalog.PortScan], MaxSeverity = IdsSeverity.Warning };

        Assert.Equal(expected, IdsService.Matches(s, Finding() with { Severity = severity }, DateTime.UtcNow));
    }

    [Fact]
    public void Suppression_MultipleClientsAndRules_MatchAny()
    {
        var s = new IdsSuppression
        {
            RuleIds = [IdsRuleCatalog.HostSweep, IdsRuleCatalog.PortScan],
            Clients = ["192.168.1.99", "aa:bb:cc:00:00:01"],
        };

        Assert.True(IdsService.Matches(s, Finding(), DateTime.UtcNow));
    }

    [Fact]
    public void Suppression_Disabled_DoesNotMatch()
    {
        var s = new IdsSuppression { RuleIds = [IdsRuleCatalog.PortScan], Enabled = false };

        Assert.False(IdsService.Matches(s, Finding(), DateTime.UtcNow));
    }

    [Fact]
    public void Suppression_WithoutCriteria_NeverMatches()
    {
        Assert.False(IdsService.Matches(new IdsSuppression(), Finding(), DateTime.UtcNow));
    }

    [Theory]
    [InlineData(" 443, 22,6000 - 6100,22", "22,443,6000-6100")]
    [InlineData("", null)]
    public void PortSpec_IsNormalized(string spec, string? expected)
    {
        Assert.Equal(expected, IdsMute.NormalizePorts(spec, out var error));
        Assert.Null(error);
    }

    [Theory]
    [InlineData("70000")]
    [InlineData("100-50")]
    [InlineData("ssh")]
    public void PortSpec_RejectsInvalid(string spec)
    {
        Assert.Null(IdsMute.NormalizePorts(spec, out var error));
        Assert.NotNull(error);
    }

    [Fact]
    public void Suppression_Expired_DoesNotMatch()
    {
        var s = new IdsSuppression { RuleIds = [IdsRuleCatalog.PortScan], ExpiresAt = DateTime.UtcNow.AddMinutes(-1) };

        Assert.False(IdsService.Matches(s, Finding(), DateTime.UtcNow));
    }

    [Theory]
    [InlineData("""[{"id":80,"name":"Malware"}]""", IdsSeverity.Critical)]
    [InlineData("""[{"id":1,"name":"Technology"},{"id":2,"name":"Cryptomining"}]""", IdsSeverity.Warning)]
    [InlineData("""[{"id":1,"name":"Technology"}]""", null)]
    public void RiskOf_CloudflareCategories(string json, IdsSeverity? expected)
    {
        Assert.Equal(expected, IdsService.RiskOf(json).Severity);
    }

    [Theory]
    [InlineData("""[{"id":117,"name":"Command and Control & Botnet","super_category_id":21}]""", IdsSeverity.Critical)]
    [InlineData("""[{"id":176,"name":"DNS Tunneling"}]""", IdsSeverity.Warning)]
    [InlineData("", null)]
    [InlineData("{}", null)]
    public void RiskOf_CloudflareRiskTypes(string json, IdsSeverity? expected)
    {
        Assert.Equal(expected, IdsService.RiskOf(json).Severity);
    }
}
