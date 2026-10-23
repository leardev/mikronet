using Microsoft.Extensions.Configuration;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Logging.Abstractions;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;
using MikrotikNetwork.Api.Services.Ids;
using MikrotikNetwork.Api.Services.Polling;
using Moq;

namespace MikrotikNetwork.Tests.Services;

public class IdsAnalyzerTests
{
    private static readonly DateTime Now = new(2026, 10, 14, 12, 0, 0, DateTimeKind.Utc);

    private static IdsClientRef Resolve(string ip) => new(ip == "192.168.1.10" ? "AA:BB:CC:00:00:01" : ip, null, ip == "192.168.1.10" ? "laptop" : ip);

    // ── IP ranges and feeds ──

    [Theory]
    [InlineData("45.9.148.0/24", "45.9.148.50", true)]
    [InlineData("45.9.148.0/24", "45.9.149.1", false)]
    [InlineData("2a0e:1c80::/29", "2a0e:1c80:1::5", true)]
    [InlineData("8.8.8.8", "8.8.8.8", true)]
    public void IpRangeSet_Contains(string range, string ip, bool expected)
    {
        var builder = new IpRangeSet.Builder();
        Assert.True(builder.Add(range));

        Assert.Equal(expected, builder.Build().Contains(ip));
    }

    [Theory]
    [InlineData("10.0.0.0/8")]
    [InlineData("192.168.0.0/16")]
    [InlineData("224.0.0.0/3")]
    [InlineData("0.0.0.0/8")]
    [InlineData("1.0.0.0/4")]
    public void IpRangeSet_RejectsPrivateAndAbsurdRanges(string range)
    {
        Assert.False(new IpRangeSet.Builder().Add(range));
    }

    [Fact]
    public void ParseEntries_HandlesEveryFeedFormat()
    {
        Assert.Equal(["1.10.16.0/20"], ThreatIntelService.ParseEntries(ThreatIntelService.FeedFormat.SpamhausJson,
            """{"cidr":"1.10.16.0/20","sblid":"SBL256894","rir":"apnic"}""" + "\n" + """{"type":"metadata","records":1}"""));
        Assert.Equal(["162.243.103.246"], ThreatIntelService.ParseEntries(ThreatIntelService.FeedFormat.Plain,
            "# Feodo\n#\n162.243.103.246\n"));
        Assert.Equal(["evil.example"], ThreatIntelService.ParseEntries(ThreatIntelService.FeedFormat.Hosts,
            "# URLhaus\n127.0.0.1\tevil.example\n"));
        Assert.Equal(["185.220.101.5", "2001:db8::1"], ThreatIntelService.ParseEntries(ThreatIntelService.FeedFormat.Onionoo,
            """{"relays":[{"or_addresses":["185.220.101.5:9001","[2001:db8::1]:9001"]}]}"""));
    }

    [Fact]
    public async Task TorRelayFeed_MatchesOnlyAdvertisedOrPorts()
    {
        // Cached feed file, every download fails: exercises the real parse + match path offline
        var dir = Directory.CreateTempSubdirectory("ids-feeds").FullName;
        await File.WriteAllTextAsync(Path.Combine(dir, "tor-relay.txt"),
            """{"relays":[{"or_addresses":["185.220.101.5:9001","[2a0b:f4c2::5]:443"]}]}""");
        try
        {
            using var db = TestDbContextFactory.Create();
            var services = new ServiceCollection();
            services.AddSingleton(db);
            var config = new ConfigurationBuilder()
                .AddInMemoryCollection(new Dictionary<string, string?> { ["ThreatIntel:CachePath"] = dir })
                .Build();
            var http = new Mock<IHttpClientFactory>();
            http.Setup(f => f.CreateClient(It.IsAny<string>())).Returns(new HttpClient(new FailingHandler()));
            var intel = new ThreatIntelService(services.BuildServiceProvider().GetRequiredService<IServiceScopeFactory>(),
                http.Object, config, NullLogger<ThreatIntelService>.Instance);

            await intel.RefreshAsync(force: false, CancellationToken.None);

            Assert.Contains(intel.MatchIp("185.220.101.5", 9001), m => m.Category == "tor-relay");
            Assert.Contains(intel.MatchIp("2a0b:f4c2:0::5", 443), m => m.Category == "tor-relay");
            // A Bitcoin node (8333) on the same host is not Tor traffic
            Assert.DoesNotContain(intel.MatchIp("185.220.101.5", 8333), m => m.Category == "tor-relay");
            Assert.DoesNotContain(intel.MatchIp("185.220.101.5"), m => m.Category == "tor-relay");
        }
        finally
        {
            Directory.Delete(dir, recursive: true);
        }
    }

    private sealed class FailingHandler : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken ct) =>
            throw new HttpRequestException("offline");
    }

    [Fact]
    public void ContainsDomainOrParent_MatchesSubdomainsButNotTld()
    {
        var set = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { "evil.example" };

        Assert.True(ThreatIntelService.ContainsDomainOrParent(set, "cdn.evil.example"));
        Assert.True(ThreatIntelService.ContainsDomainOrParent(set, "evil.example"));
        Assert.False(ThreatIntelService.ContainsDomainOrParent(set, "notevil.example"));
        Assert.False(ThreatIntelService.ContainsDomainOrParent(new HashSet<string> { "example" }, "foo.example"));
    }

    [Theory]
    [InlineData("8.8.8.8", true)]
    [InlineData("192.168.1.1", false)]
    [InlineData("100.64.1.1", false)]
    [InlineData("172.20.0.1", false)]
    [InlineData("2001:4860::1", true)]
    [InlineData("fd00::1", false)]
    [InlineData("fe80::1", false)]
    public void IsPublicIp(string ip, bool expected) => Assert.Equal(expected, NetworkHelpers.IsPublicIp(ip));

    // ── DNS ──

    [Theory]
    [InlineData("a.b.example.com", "example.com")]
    [InlineData("www.bbc.co.uk", "bbc.co.uk")]
    [InlineData("example.com", "example.com")]
    public void BaseDomain(string domain, string expected) => Assert.Equal(expected, DnsAnalyzer.BaseDomain(domain));

    [Theory]
    [InlineData("stackoverflow", false)]
    [InlineData("google", false)]
    [InlineData("xkqzvbnmtrwp", true)]
    [InlineData("a7k29xq4mz8r", true)]
    [InlineData("microsoftonline", false)]
    public void LooksGenerated(string label, bool expected) => Assert.Equal(expected, DnsAnalyzer.LooksGenerated(label));

    [Fact]
    public void Dns_BlocklistedDomain_IsReported()
    {
        var intel = new DomainIntel("evil.example");
        var analyzer = new DnsAnalyzer(intel, Resolve);

        var finding = Assert.Single(analyzer.Observe("192.168.1.10", "cdn.evil.example", "A", Now));

        Assert.Equal(IdsRuleCatalog.DnsThreat, finding.RuleId);
        Assert.Equal("AA:BB:CC:00:00:01", finding.ClientKey);
        Assert.Contains("laptop", finding.Detail);
    }

    [Fact]
    public void Dns_Tunnelling_FiresAfterManyLongUniqueSubdomains()
    {
        var analyzer = new DnsAnalyzer(NoThreatIntel.Instance, Resolve);
        IReadOnlyList<IdsFinding> last = [];
        for (var i = 0; i < IdsRuleSet.Default.Params(IdsRuleCatalog.DnsTunnel).Int("uniqueNames", 0); i++)
            last = analyzer.Observe("192.168.1.10", $"{Guid.NewGuid():N}{i}.t.tunnel.example", "TXT", Now.AddSeconds(i));

        Assert.Contains(last, f => f.RuleId == IdsRuleCatalog.DnsTunnel);
    }

    [Fact]
    public void Dns_Tunnelling_IgnoresAllowlistedReputationLookups()
    {
        var analyzer = new DnsAnalyzer(NoThreatIntel.Instance, Resolve);
        var findings = new List<IdsFinding>();
        for (var i = 0; i < 150; i++)
            findings.AddRange(analyzer.Observe("192.168.1.10", $"{Guid.NewGuid():N}.avqs.mcafee.com", "A", Now));

        Assert.DoesNotContain(findings, f => f.RuleId == IdsRuleCatalog.DnsTunnel);
    }

    [Fact]
    public void Dns_Dga_FiresOnManyRandomDomains()
    {
        var analyzer = new DnsAnalyzer(NoThreatIntel.Instance, Resolve);
        string[] labels = ["xkqzvbnmtrwp", "qwrtzpsdfghj", "zxcvbnmlkjhg", "pqwrtzxcvbnm", "mnbvcxzlkjhg",
            "hjklzxcvbnmq", "tzrwqpsdfgkl", "vbnmzxcwrtpq", "lkjhgfdszxcv", "rtzpqwxcvbnm"];

        var findings = labels.SelectMany(l => analyzer.Observe("192.168.1.10", $"{l}.com", "A", Now)).ToList();

        Assert.Contains(findings, f => f.RuleId == IdsRuleCatalog.Dga);
    }

    [Fact]
    public void Dns_SingleLabelAndLocalNames_AreIgnored()
    {
        var analyzer = new DnsAnalyzer(new DomainIntel("nas.lan"), Resolve);

        Assert.Empty(analyzer.Observe("192.168.1.10", "xkqzvbnmtrwp", "A", Now));
        Assert.Empty(analyzer.Observe("192.168.1.10", "nas.lan", "A", Now));
    }

    private sealed class DomainIntel(string listed) : IThreatIntelLookup
    {
        public IReadOnlyList<ThreatMatch> MatchIp(string ip, int? port = null) => [];
        public IReadOnlyList<ThreatMatch> MatchDomain(string domain) =>
            ThreatIntelService.ContainsDomainOrParent(new HashSet<string> { listed }, domain)
                ? [new ThreatMatch("urlhaus", "URLhaus", IdsSeverity.Critical, "malware")]
                : [];
    }

    // ── Router log ──

    private static RouterLogAnalyzer LogAnalyzer() => new(Resolve, user => user == "mikronet");

    private static RouterLogEntry Log(string topics, string message, int second = 0) =>
        new() { Timestamp = Now.AddSeconds(second), Topics = topics, Message = message };

    [Fact]
    public void Log_LoginFailures_EscalateToBruteForce()
    {
        var analyzer = LogAnalyzer();
        IReadOnlyList<IdsFinding> last = [];
        for (var i = 0; i < IdsRuleSet.Default.Params(IdsRuleCatalog.LoginFailure).Int("criticalCount", 0); i++)
            last = analyzer.Observe(Log("system,error,critical", "login failure for user admin from 185.220.101.5 via ssh", i));

        var finding = Assert.Single(last);
        Assert.Equal(IdsRuleCatalog.LoginFailure, finding.RuleId);
        Assert.Equal(IdsSeverity.Critical, finding.Severity);
        Assert.Equal("185.220.101.5", finding.PeerIp);
    }

    [Fact]
    public void Log_SingleLanFailure_IsInfo()
    {
        var finding = Assert.Single(LogAnalyzer().Observe(Log("system,error,critical", "login failure for user admin from 192.168.1.10 via winbox")));

        Assert.Equal(IdsSeverity.Info, finding.Severity);
        Assert.Equal("AA:BB:CC:00:00:01", finding.ClientKey);
    }

    [Fact]
    public void Log_ServiceAccountApiLogin_IsIgnored_PublicLoginWarns()
    {
        var analyzer = LogAnalyzer();

        Assert.Empty(analyzer.Observe(Log("system,info,account", "user mikronet logged in from 192.168.1.5 via api")));
        var finding = Assert.Single(analyzer.Observe(Log("system,info,account", "user admin logged in from 8.8.8.8 via winbox")));
        Assert.Equal(IdsSeverity.Warning, finding.Severity);
    }

    [Theory]
    [InlineData("filter rule changed by admin", "admin", IdsSeverity.Warning)]
    [InlineData("item added by winbox-3.40/tcp-msg(winbox):admin@192.168.1.10 (/system scheduler add name=x on-event=y)", "admin", IdsSeverity.Warning)]
    [InlineData("interface comment changed by admin", "admin", IdsSeverity.Info)]
    public void Log_ConfigChanges(string message, string user, IdsSeverity severity)
    {
        var finding = Assert.Single(LogAnalyzer().Observe(Log("system,info", message)));

        Assert.Equal(IdsRuleCatalog.ConfigChange, finding.RuleId);
        Assert.Equal($"config|{user}", finding.Key);
        Assert.Equal(severity, finding.Severity);
    }

    [Fact]
    public void Log_FirewallHits_BecomeAScanAfterManyPorts()
    {
        var analyzer = LogAnalyzer();
        IReadOnlyList<IdsFinding> last = [];
        for (var port = 20; port < 20 + IdsRuleSet.Default.Params(IdsRuleCatalog.FirewallLog).Int("scanPorts", 0); port++)
            last = analyzer.Observe(Log("firewall,info",
                $"WAN-DROP input: in:ether1 out:(unknown 0), connection-state:new src-mac 00:11:22:33:44:55, proto TCP (SYN), 45.9.148.50:51234->93.184.216.34:{port}, len 60"));

        var finding = Assert.Single(last);
        Assert.Equal(IdsRuleCatalog.FirewallLog, finding.RuleId);
        Assert.Equal(IdsSeverity.Warning, finding.Severity);
        Assert.Equal("fwlog|WAN-DROP|45.9.148.50", finding.Key);
        Assert.Equal("45.9.148.50", finding.PeerIp);
    }

    [Fact]
    public void Log_FirewallHitsFromManyInternetSources_RollUpIntoOneIncident()
    {
        var analyzer = LogAnalyzer();
        var keys = Enumerable.Range(1, 50)
            .SelectMany(i => analyzer.Observe(Log("firewall,info",
                $"WAN-DROP input: in:ether1 out:(unknown 0), proto TCP (SYN), 45.9.148.{i}:51234->93.184.216.34:22, len 60")))
            .Select(f => f.Key)
            .Distinct()
            .ToList();

        Assert.Equal(["fwlog|WAN-DROP|*"], keys);
    }

    [Theory]
    [InlineData("1.2.3.4:80", "1.2.3.4", 80)]
    [InlineData("1.2.3.4", "1.2.3.4", null)]
    [InlineData("[2001:db8::1]:443", "2001:db8::1", 443)]
    [InlineData("2001:db8::1", "2001:db8::1", null)]
    public void SplitEndpoint(string text, string ip, int? port)
    {
        Assert.Equal((ip, port), RouterLogAnalyzer.SplitEndpoint(text));
    }

    // ── ARP and address lists ──

    private static PolledArpEntry Arp(string mac, params string[] ips) =>
        new(mac, ips[0], null, "bridge", null, true, new HashSet<string>(ips));

    [Fact]
    public void Arp_IpMovingWhileOldMacStaysPresent_IsAConflict()
    {
        var analyzer = new ArpAnalyzer();
        var device = Guid.NewGuid();
        IdsClientRef ResolveMac(string mac) => new(mac, mac, mac);

        analyzer.Observe(device, [Arp("AA:00:00:00:00:01", "192.168.1.10"), Arp("AA:00:00:00:00:02", "192.168.1.20")], new HashSet<string>(), ResolveMac, Now);
        var findings = analyzer.Observe(device,
            [Arp("AA:00:00:00:00:02", "192.168.1.10", "192.168.1.20"), Arp("AA:00:00:00:00:01", "192.168.1.11")],
            new HashSet<string> { "192.168.1.10" }, ResolveMac, Now.AddSeconds(5));

        var finding = Assert.Single(findings, f => f.RuleId == IdsRuleCatalog.ArpConflict);
        Assert.Equal(IdsSeverity.Critical, finding.Severity);
    }

    [Fact]
    public void Arp_DhcpReassignment_IsNotAConflict()
    {
        var analyzer = new ArpAnalyzer();
        var device = Guid.NewGuid();
        IdsClientRef ResolveMac(string mac) => new(mac, mac, mac);

        analyzer.Observe(device, [Arp("AA:00:00:00:00:01", "192.168.1.10")], new HashSet<string>(), ResolveMac, Now);
        var findings = analyzer.Observe(device, [Arp("AA:00:00:00:00:02", "192.168.1.10")], new HashSet<string>(), ResolveMac, Now.AddMinutes(1));

        Assert.Empty(findings);
    }

    [Fact]
    public void Arp_OneMacManyIps()
    {
        var findings = new ArpAnalyzer().Observe(Guid.NewGuid(),
            [Arp("AA:00:00:00:00:01", "192.168.1.10", "192.168.1.11", "192.168.1.12", "192.168.1.13", "192.168.1.14")],
            new HashSet<string>(), mac => new(mac, mac, mac), Now);

        Assert.Single(findings, f => f.RuleId == IdsRuleCatalog.ArpMultiIp);
    }

    [Theory]
    [InlineData("port_scanners", "*scan*", true)]
    [InlineData("ssh_stage3", "ssh_stage*", true)]
    [InlineData("ssh_stage3", "*stage", false)]
    [InlineData("allowed", "*scan*", false)]
    [InlineData("blacklist", "blacklist", true)]
    public void AddressList_PatternMatching(string name, string pattern, bool expected) =>
        Assert.Equal(expected, AddressListRules.MatchesPattern(name, pattern));

    [Fact]
    public void AddressList_LanHostsIndividually_InternetRolledUp()
    {
        Dictionary<string, string> Row(string list, string address, string dynamic = "true") =>
            new() { ["list"] = list, ["address"] = address, ["dynamic"] = dynamic, ["timeout"] = "1d" };

        var findings = AddressListRules.Evaluate(Guid.NewGuid(),
        [
            Row("port_scanners", "192.168.1.10"),
            Row("port_scanners", "45.9.148.50"),
            Row("port_scanners", "45.9.148.51"),
            Row("port_scanners", "45.9.148.52", dynamic: "false"),
            Row("allowed", "8.8.8.8"),
        ], AddressListRules.DefaultPatterns, Resolve, Now);

        Assert.Equal(2, findings.Count);
        Assert.Contains(findings, f => f.Key == "addrlist|port_scanners|192.168.1.10" && f.Severity == IdsSeverity.Warning);
        Assert.Contains(findings, f => f.Key == "addrlist|port_scanners" && f.Metric == 2);
    }

    [Fact]
    public void RouterHardening_FlagsClearTextServicesAndProxies()
    {
        var device = Guid.NewGuid();
        var tables = new Dictionary<string, IReadOnlyList<Dictionary<string, string>>>
        {
            ["/ip/service/print"] =
            [
                new() { ["name"] = "telnet", ["port"] = "23", ["disabled"] = "false", ["address"] = "" },
                new() { ["name"] = "ftp", ["port"] = "21", ["disabled"] = "true" },
                new() { ["name"] = "www", ["port"] = "80", ["disabled"] = "false", ["address"] = "192.168.88.0/24" },
                new() { ["name"] = "api", ["port"] = "8728", ["disabled"] = "false" },
            ],
            ["/ip/socks/print"] = [new() { ["enabled"] = "true" }],
            ["/ip/upnp/print"] = [new() { ["enabled"] = "false" }],
            ["/user/print"] = [new() { ["name"] = "admin", ["disabled"] = "false" }],
        };

        var findings = RouterHardeningRules.Evaluate(device, "gw", tables, new HashSet<string>(["admin-user"]), DateTime.UtcNow);

        Assert.Equal(IdsSeverity.Warning, Assert.Single(findings, f => f.Key.EndsWith("service-telnet")).Severity);
        Assert.Equal(IdsSeverity.Info, Assert.Single(findings, f => f.Key.EndsWith("service-www")).Severity);
        Assert.Equal(IdsSeverity.Warning, Assert.Single(findings, f => f.Key.EndsWith("socks")).Severity);
        Assert.DoesNotContain(findings, f => f.Key.EndsWith("service-ftp") || f.Key.EndsWith("service-api") || f.Key.EndsWith("upnp"));
        Assert.DoesNotContain(findings, f => f.Key.EndsWith("admin-user")); // ignored
        Assert.All(findings, f => Assert.Equal(IdsRuleCatalog.RouterHardening, f.RuleId));
    }

    [Fact]
    public void ParseUrlhausCsv_KeepsHostsOfOnlineUrls()
    {
        const string csv = """
            ################################################################
            # abuse.ch URLhaus Database Dump (CSV - recent URLs only)      #
            # id,dateadded,url,url_status,last_online,threat,tags,urlhaus_link,reporter
            "3001","2026-10-23 10:00:00","http://evil.example/bin.sh","online","2026-10-23 10:05:00","malware_download","elf","https://urlhaus.abuse.ch/url/3001/","r"
            "3002","2026-10-23 09:00:00","https://gone.example/x.exe","offline","","malware_download","exe","https://urlhaus.abuse.ch/url/3002/","r"
            "3003","2026-10-23 08:00:00","http://203.0.113.9:8080/i","online","","malware_download","mozi","https://urlhaus.abuse.ch/url/3003/","r"
            """;

        Assert.Equal(["evil.example", "203.0.113.9"], ThreatIntelService.ParseEntries(ThreatIntelService.FeedFormat.UrlhausCsv, csv));
    }

    [Fact]
    public void ParseThreatFoxJson_ReadsDomainAndUrlIocs()
    {
        const string json = """
            {
              "1": [{ "ioc_value": "c2.evil.example", "ioc_type": "domain", "threat_type": "botnet_cc" }],
              "2": [{ "ioc_value": "https://payload.example/a.zip", "ioc_type": "url" }],
              "3": [{ "ioc_value": "198.51.100.7:443", "ioc_type": "ip:port" }],
              "4": [{ "ioc_value": "d41d8cd98f00b204e9800998ecf8427e", "ioc_type": "md5_hash" }]
            }
            """;

        Assert.Equal(["c2.evil.example", "payload.example"], ThreatIntelService.ParseEntries(ThreatIntelService.FeedFormat.ThreatFoxJson, json));
    }

    [Fact]
    public void AbuseChFeeds_RequireAuthKey_OthersDoNot()
    {
        var keyed = ThreatIntelService.Feeds.Where(f => f.RequiresAuthKey).Select(f => f.Id).Order();
        Assert.Equal(["threatfox", "urlhaus"], keyed);
    }
}
