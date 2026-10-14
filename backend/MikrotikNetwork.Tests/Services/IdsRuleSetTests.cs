using System.Text.Json.Nodes;
using Microsoft.Extensions.Configuration;
using Microsoft.Extensions.Logging.Abstractions;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services.Ids;
using MikrotikNetwork.Api.Services.Polling;

namespace MikrotikNetwork.Tests.Services;

public sealed class IdsRuleSetTests : IDisposable
{
    private static readonly DateTime Now = new(2026, 10, 14, 12, 0, 0, DateTimeKind.Utc);
    private readonly string _dir = Path.Combine(Path.GetTempPath(), $"ids-rules-{Guid.NewGuid():N}");

    public IdsRuleSetTests() => Directory.CreateDirectory(_dir);

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    private static ActiveConnectionDto Conn(
        string peer, int? port, string proto = "TCP", string client = "192.168.1.10", string? domain = null,
        bool inbound = false, string app = "HTTPS", long tx = 100, long rx = 100, string? clientName = null) =>
        new($"{client}|{peer}|{port}|{proto}", Guid.Empty, "router", proto, client, "AA:BB:CC:00:00:01", clientName, null, null,
            peer, port, null, domain, app, null, null, null, null, tx, rx, tx + rx, 0, 0, 1, "established",
            false, true, 0, true, null, 60, inbound);

    private static IReadOnlyList<IdsFinding> Evaluate(IdsRuleSet rules, params ActiveConnectionDto[] rows) =>
        ConnectionRules.Evaluate(rows, new ConnectionRuleContext(Now, c => c.ClientName ?? c.ClientIp, NoThreatIntel.Instance, _ => null, rules));

    private static IdsRuleSet WithOverride(string json) =>
        IdsRuleSet.Parse(IdsRuleSet.Merge(IdsRuleSet.LoadDefaultJson(), (JsonObject)JsonNode.Parse(json)!));

    [Fact]
    public void DefaultRules_CoverEveryRuleTheCodeRaises()
    {
        var ids = typeof(IdsRuleCatalog).GetFields().Select(f => (string)f.GetValue(null)!);

        foreach (var id in ids)
            Assert.NotNull(IdsRuleSet.Default.Find(id));
    }

    [Theory]
    [InlineData("UDP", 123, "stratum2-1.ntp.techfak.net", false)]
    [InlineData("TCP", 4460, "stratum2-1.ntp.techfak.net", false)]
    [InlineData("TCP", 123, "stratum1.time.example.org", false)]
    [InlineData("TCP", 3333, "stratum.example-pool.com", true)]
    [InlineData("TCP", 4444, "xmr-eu1.nanopool.org", true)]
    [InlineData("UDP", 4444, "xmr-eu1.nanopool.org", false)]
    public void Mining_TellsTimeServersFromPools(string proto, int port, string domain, bool expected)
    {
        var findings = Evaluate(IdsRuleSet.Default, Conn("129.70.132.34", port, proto, domain: domain));

        Assert.Equal(expected, findings.Any(f => f.RuleId == IdsRuleCatalog.Mining));
    }

    [Fact]
    public void Override_ExcludeByClientName_SilencesDnsBypassForThatClientOnly()
    {
        var rules = WithOverride("""
            { "rules": [ { "id": "dns-bypass", "exclude": [ { "client": ["dc01.focken.loc"] } ] } ] }
            """);

        var findings = Evaluate(rules,
            Conn("8.8.8.8", 53, "UDP", client: "192.168.40.11", clientName: "dc01.focken.loc"),
            Conn("8.8.8.8", 53, "UDP", client: "192.168.40.50", clientName: "laptop") with { ClientMac = "AA:BB:CC:00:00:02" });

        var finding = Assert.Single(findings, f => f.RuleId == IdsRuleCatalog.DnsBypass);
        Assert.Equal("192.168.40.50", finding.ClientIp);
    }

    [Fact]
    public void Override_PatchesOnlyTheGivenFields()
    {
        var rules = WithOverride("""{ "rules": [ { "id": "port-scan", "having": { "portCount": { "gte": 5 } } } ] }""");
        var rows = Enumerable.Range(1000, 6).Select(p => Conn("8.8.4.4", p, rx: 0)).ToArray();

        var finding = Assert.Single(Evaluate(rules, rows), f => f.RuleId == IdsRuleCatalog.PortScan);

        // The silent-ratio requirement and the title came through from the defaults
        Assert.Equal("Possible port scan", finding.Title);
        Assert.Equal(6, finding.Metric);
    }

    [Fact]
    public void Override_DisabledRule_NeverFires()
    {
        var rules = WithOverride("""{ "rules": [ { "id": "dns-doh", "enabled": false } ] }""");

        Assert.False(rules.IsEnabled(IdsRuleCatalog.DnsOverHttps));
        Assert.DoesNotContain(Evaluate(rules, Conn("1.1.1.1", 443)), f => f.RuleId == IdsRuleCatalog.DnsOverHttps);
    }

    [Fact]
    public void Override_ListAppend_ExtendsTheDefaultList()
    {
        var rules = WithOverride("""{ "lists": { "miningDomains+": ["pool.example.net"] } }""");

        Assert.Contains(Evaluate(rules, Conn("51.15.1.1", 3333, domain: "eu.pool.example.net")), f => f.RuleId == IdsRuleCatalog.Mining);
        Assert.Contains(Evaluate(rules, Conn("51.15.1.1", 3333, domain: "xmr.nanopool.org")), f => f.RuleId == IdsRuleCatalog.Mining);
    }

    [Fact]
    public void Override_NewRule_WithAggregateTemplateAndEscalation()
    {
        var rules = WithOverride("""
            {
              "rules": [{
                "id": "telnet-lan",
                "title": "Telnet on the LAN",
                "severity": "info",
                "match": { "port": 23, "peer": "private", "clientIp": "192.168.1.0/24" },
                "groupBy": ["client"],
                "aggregate": { "hostCount": { "countDistinct": "peer" } },
                "metric": "hostCount",
                "escalate": [ { "gte": 3, "severity": "warning" } ],
                "detail": "{client} uses Telnet with {hostCount|n:host}: {peers|list}"
              }]
            }
            """);

        var finding = Assert.Single(
            Evaluate(rules, [.. Enumerable.Range(1, 4).Select(i => Conn($"192.168.1.{100 + i}", 23))]),
            f => f.RuleId == "telnet-lan");

        Assert.Equal(IdsSeverity.Warning, finding.Severity);
        Assert.Equal("Telnet on the LAN", finding.Title);
        Assert.Equal("192.168.1.10 uses Telnet with 4 hosts: 192.168.1.101, 192.168.1.102, 192.168.1.103 +1", finding.Detail);
    }

    [Theory]
    [InlineData("""{ "rules": [ { "id": "dns-doh", "match": { "prot": "tcp" } } ] }""", "match.prot")]
    [InlineData("""{ "rules": [ { "id": "dns-doh", "detail": "{clinet}" } ] }""", "{clinet}")]
    [InlineData("""{ "rules": [ { "id": "dns-doh", "match": { "peerIp": "@nope" } } ] }""", "@nope")]
    [InlineData("""{ "rules": [ { "id": "dns-tunnel", "params": { "windowMinute": 5 } } ] }""", "windowMinute")]
    [InlineData("""{ "rules": [ { "id": "port-scan", "having": { "nothing": { "gte": 1 } } } ] }""", "having.nothing")]
    [InlineData("""{ "rules": [ { "id": "dns-doh", "match": { "txBytes": "lots" } } ] }""", "txBytes")]
    [InlineData("""{ "rules": [ { "id": "x", "title": "X", "severity": "loud", "detail": "d" } ] }""", "severity")]
    [InlineData("""{ "rules": [ { "id": "unanswered", "suppressedBy": ["ghost"] } ] }""", "ghost")]
    public void InvalidOverride_NamesTheProblem(string json, string expected)
    {
        var ex = Assert.Throws<IdsRuleException>(() => WithOverride(json));

        Assert.Contains(expected, ex.Message);
    }

    [Fact]
    public void Store_BrokenFile_KeepsPreviousRulesAndReportsTheError()
    {
        var path = Path.Combine(_dir, "rules.json");
        File.WriteAllText(path, """{ "rules": [ { "id": "dns-doh", "enabled": false } ] }""");
        var store = new IdsRuleStore(
            new ConfigurationBuilder().AddInMemoryCollection(new Dictionary<string, string?> { ["Ids:RulesFile"] = path }).Build(),
            NullLogger<IdsRuleStore>.Instance);

        Assert.Null(store.Status.Error);
        Assert.False(store.Current.IsEnabled(IdsRuleCatalog.DnsOverHttps));
        Assert.Equal(["dns-doh"], store.Status.CustomizedRules);

        File.WriteAllText(path, """{ "rules": [ { "id": "dns-doh", "enabled": "nope" """);
        File.SetLastWriteTimeUtc(path, DateTime.UtcNow.AddSeconds(5));
        Assert.True(store.ReloadIfChanged());

        Assert.NotNull(store.Status.Error);
        Assert.False(store.Current.IsEnabled(IdsRuleCatalog.DnsOverHttps));

        File.Delete(path);
        Assert.True(store.ReloadIfChanged());
        Assert.Null(store.Status.Error);
        Assert.True(store.Current.IsEnabled(IdsRuleCatalog.DnsOverHttps));
    }

    [Fact]
    public void Findings_ExplainWhyTheyFired()
    {
        var risky = Assert.Single(Evaluate(IdsRuleSet.Default, Conn("8.8.8.8", 3389, inbound: true)), f => f.RuleId == IdsRuleCatalog.RiskyPort);
        var scan = Assert.Single(
            Evaluate(IdsRuleSet.Default, [.. Enumerable.Range(1000, 20).Select(p => Conn("8.8.4.4", p, rx: 0))]),
            f => f.RuleId == IdsRuleCatalog.PortScan);
        var mining = Assert.Single(
            Evaluate(IdsRuleSet.Default, Conn("51.15.1.1", 3333, domain: "stratum.example-pool.com")),
            f => f.RuleId == IdsRuleCatalog.Mining);

        Assert.Contains("port 3389 ∈ @riskyPorts", risky.Why);
        Assert.Contains("peer 8.8.8.8 (public)", risky.Why);
        Assert.Contains("case direction inbound", risky.Why);
        Assert.Contains("portCount 20 ≥ 15", scan.Why);
        Assert.Contains("20 flows grouped by client, peer", scan.Why);
        Assert.Contains("domain stratum.example-pool.com (contains stratum)", mining.Why);
        Assert.Contains(mining.Why, w => w.StartsWith("not any of (") && w.Contains("domain label @timeServerLabels"));
    }

    [Fact]
    public void DetectorParams_ReachTheAnalyzers()
    {
        var rules = WithOverride("""{ "rules": [ { "id": "arp-multi-ip", "params": { "threshold": 2 }, "severity": "critical" } ] }""");
        var analyzer = new ArpAnalyzer(() => rules);

        var findings = analyzer.Observe(Guid.NewGuid(),
            [new PolledArpEntry("AA:BB:CC:00:00:09", "192.168.1.5", null, "bridge", null, true, new HashSet<string>(["192.168.1.5", "192.168.1.6"]))],
            new HashSet<string>(), mac => new IdsClientRef(mac, mac, mac), Now);

        Assert.Equal(IdsSeverity.Critical, Assert.Single(findings).Severity);
    }
}
