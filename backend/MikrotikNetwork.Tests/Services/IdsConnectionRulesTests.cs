using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services.Ids;

namespace MikrotikNetwork.Tests.Services;

public class IdsConnectionRulesTests
{
    private static readonly DateTime Now = new(2026, 10, 14, 12, 0, 0, DateTimeKind.Utc);
    private static readonly Guid Device = Guid.NewGuid();

    private static ActiveConnectionDto Conn(
        string peer, int? port, string proto = "TCP", string client = "192.168.1.10", string? mac = "AA:BB:CC:00:00:01",
        long tx = 100, long rx = 100, string? state = "established", string app = "HTTPS", string? domain = null,
        int count = 1, bool inbound = false, long rate = 0) =>
        new($"{Device}|{client}|{peer}|{port}|{proto}", Device, "router", proto, client, mac, null, null, null,
            peer, port, null, domain, app, null, null, null, null, tx, rx, tx + rx, rate, 0, count, state,
            false, true, 0, true, null, 60, inbound);

    private sealed class FakeIntel(Dictionary<string, ThreatMatch[]> ips, Dictionary<string, ThreatMatch[]>? domains = null) : IThreatIntelLookup
    {
        public IReadOnlyList<ThreatMatch> MatchIp(string ip, int? port = null) => ips.GetValueOrDefault(ip) ?? [];
        public IReadOnlyList<ThreatMatch> MatchDomain(string domain) => domains?.GetValueOrDefault(domain) ?? [];
    }

    private static IReadOnlyList<IdsFinding> Evaluate(IEnumerable<ActiveConnectionDto> rows, IThreatIntelLookup? intel = null,
        Func<string, DateTime?>? firstSeen = null) =>
        ConnectionRules.Evaluate(rows.ToList(), new ConnectionRuleContext(
            Now, c => c.ClientName ?? c.ClientIp, intel ?? NoThreatIntel.Instance, firstSeen ?? (_ => null)));

    [Fact]
    public void PortScan_ManySilentPortsOnOnePeer_IsCritical()
    {
        var rows = Enumerable.Range(1000, 20).Select(p => Conn("8.8.4.4", p, rx: 0, state: "syn-sent"));

        var finding = Assert.Single(Evaluate(rows), f => f.RuleId == IdsRuleCatalog.PortScan);

        Assert.Equal(IdsSeverity.Critical, finding.Severity);
        Assert.Equal("AA:BB:CC:00:00:01", finding.ClientKey);
        Assert.Equal("8.8.4.4", finding.PeerIp);
        Assert.Equal(20, finding.Metric);
        Assert.Equal(20, finding.FlowIds.Count);
    }

    [Fact]
    public void PortScan_AnsweredPorts_AreNotAScan()
    {
        var rows = Enumerable.Range(1000, 20).Select(p => Conn("8.8.4.4", p, rx: 5000));

        Assert.DoesNotContain(Evaluate(rows), f => f.RuleId == IdsRuleCatalog.PortScan);
    }

    [Fact]
    public void HostSweep_SamePortOnManyHosts_SuppressesUnansweredWarning()
    {
        var rows = Enumerable.Range(1, 30).Select(i => Conn($"10.0.0.{i}", 445, rx: 0, state: "syn-sent"));

        var findings = Evaluate(rows);

        Assert.Contains(findings, f => f.RuleId == IdsRuleCatalog.HostSweep && f.Port == 445);
        Assert.DoesNotContain(findings, f => f.RuleId == IdsRuleCatalog.Unanswered);
    }

    [Fact]
    public void RiskyPort_Inbound_IsReportedAsExposure()
    {
        var finding = Assert.Single(Evaluate([Conn("8.8.8.8", 3389, inbound: true)]), f => f.RuleId == IdsRuleCatalog.RiskyPort);

        Assert.Contains("exposed", finding.Title);
    }

    [Fact]
    public void RiskyPort_Udp_IsIgnored_ButInboundUdpIsStillAPortForward()
    {
        // Steam game traffic on UDP 27017 is not MongoDB (which is TCP only).
        var findings = Evaluate([
            Conn("155.133.248.38", 27017, proto: "UDP", app: "Steam", tx: 64, rx: 72),
            Conn("8.8.8.8", 27017, proto: "UDP", inbound: true, app: "Unknown"),
        ]);

        Assert.DoesNotContain(findings, f => f.RuleId == IdsRuleCatalog.RiskyPort);
        Assert.Contains(findings, f => f.RuleId == "port-forward" && f.Port == 27017);
        Assert.Contains(Evaluate([Conn("155.133.248.38", 27017)]), f => f.RuleId == IdsRuleCatalog.RiskyPort);
    }

    [Fact]
    public void RiskyPort_LanPeer_IsIgnored()
    {
        Assert.DoesNotContain(Evaluate([Conn("192.168.1.20", 445)]), f => f.RuleId == IdsRuleCatalog.RiskyPort);
    }

    [Fact]
    public void Unclassified_IsLiveOnly()
    {
        var finding = Assert.Single(Evaluate([Conn("8.8.8.8", 5555, app: "TCP/5555", rate: 500_000)]), f => f.RuleId == IdsRuleCatalog.Unclassified);

        Assert.False(finding.Persist);
    }

    [Fact]
    public void ThreatIntel_OutboundMatch_IsCritical_InboundIsCappedAtWarning()
    {
        var intel = new FakeIntel(new()
        {
            ["45.9.148.50"] = [new ThreatMatch("feodo", "Feodo", IdsSeverity.Critical, "botnet-c2")],
        });

        var outbound = Assert.Single(Evaluate([Conn("45.9.148.50", 443)], intel), f => f.RuleId == IdsRuleCatalog.ThreatIntel);
        var inbound = Assert.Single(Evaluate([Conn("45.9.148.50", 22, inbound: true)], intel), f => f.RuleId == IdsRuleCatalog.ThreatIntel);

        Assert.Equal(IdsSeverity.Critical, outbound.Severity);
        Assert.Equal(IdsSeverity.Warning, inbound.Severity);
    }

    [Fact]
    public void Tor_RelayMatch_IsSeparateFromThreatIntel()
    {
        var intel = new FakeIntel(new()
        {
            ["185.220.101.5"] = [new ThreatMatch("tor-relay", "Tor relays", IdsSeverity.Warning, "tor-relay")],
        });

        var findings = Evaluate([Conn("185.220.101.5", 9001)], intel);

        Assert.Contains(findings, f => f.RuleId == IdsRuleCatalog.Tor);
        Assert.DoesNotContain(findings, f => f.RuleId == IdsRuleCatalog.ThreatIntel);
    }

    [Fact]
    public void Tor_UdpFlows_AreNeverTor()
    {
        var intel = new FakeIntel(new()
        {
            ["185.220.101.5"] = [
                new ThreatMatch("tor-relay", "Tor relays", IdsSeverity.Warning, "tor-relay"),
                new ThreatMatch("tor-exit", "Tor exit nodes", IdsSeverity.Info, "tor-exit")],
        });

        var findings = Evaluate([
            Conn("185.220.101.5", 123, proto: "UDP", app: "NTP"),
            Conn("185.220.101.5", 123, proto: "UDP", app: "NTP", inbound: true),
        ], intel);

        Assert.DoesNotContain(findings, f => f.RuleId == IdsRuleCatalog.Tor);
    }

    [Fact]
    public void Smtp_And_Mining_AreDetected()
    {
        var findings = Evaluate([
            Conn("8.8.8.8", 25),
            Conn("51.15.1.1", 4444, domain: "xmr-eu1.nanopool.org"),
        ]);

        Assert.Contains(findings, f => f.RuleId == IdsRuleCatalog.OutboundSmtp);
        Assert.Contains(findings, f => f.RuleId == IdsRuleCatalog.Mining);
    }

    [Fact]
    public void Mining_NtpStratumHosts_AreNotMiningPools()
    {
        var findings = Evaluate([
            Conn("129.70.132.34", 123, proto: "UDP", app: "NTP", domain: "stratum2-1.ntp.techfak.net"),
            Conn("129.70.132.34", 4460, app: "NTS", domain: "stratum2-1.ntp.techfak.net"),
            Conn("51.15.1.1", 3333, app: "TCP/3333", domain: "stratum.example-pool.com"),
        ]);

        var finding = Assert.Single(findings, f => f.RuleId == IdsRuleCatalog.Mining);
        Assert.Equal("51.15.1.1", finding.PeerIp);
    }

    [Fact]
    public void LateralMovement_AdminPortsOnManyLanHosts()
    {
        var rows = Enumerable.Range(1, 12).Select(i => Conn($"192.168.1.{100 + i}", 22, rx: 4000));

        var finding = Assert.Single(Evaluate(rows), f => f.RuleId == IdsRuleCatalog.LateralMovement);

        Assert.Equal(12, finding.Metric);
    }

    [Fact]
    public void LongLived_UnnamedUnclassified_AfterThreshold()
    {
        var conn = Conn("8.8.8.8", 8443, app: "TCP/8443");

        Assert.DoesNotContain(Evaluate([conn], firstSeen: _ => Now.AddHours(-1)), f => f.RuleId == IdsRuleCatalog.LongLived);
        Assert.Contains(Evaluate([conn], firstSeen: _ => Now.AddHours(-7)), f => f.RuleId == IdsRuleCatalog.LongLived);
    }

    [Fact]
    public void RouterOriginatedAndClosedFlows_AreIgnored()
    {
        var routerOwn = Conn("8.8.8.8", 445) with { IsRouterOriginated = true };
        var closed = Conn("8.8.8.8", 3389) with { IsOpen = false };

        Assert.Empty(Evaluate([routerOwn, closed]));
    }

    [Fact]
    public void DohResolver_IsInfo()
    {
        var finding = Assert.Single(Evaluate([Conn("1.1.1.1", 443)]), f => f.RuleId == IdsRuleCatalog.DnsOverHttps);

        Assert.Equal(IdsSeverity.Info, finding.Severity);
    }

    [Fact]
    public void VpnTunnel_WireGuard_IsInfo()
    {
        var finding = Assert.Single(Evaluate([Conn("185.65.135.10", 51820, proto: "UDP", app: "WireGuard")]), f => f.RuleId == "vpn-tunnel");

        Assert.Equal(IdsSeverity.Info, finding.Severity);
        Assert.Contains("WireGuard", finding.Detail);
    }

    [Fact]
    public void VpnTunnel_Pptp_IsWarning()
    {
        var finding = Assert.Single(Evaluate([Conn("185.65.135.10", 1723, app: "PPTP VPN")]), f => f.RuleId == "vpn-tunnel");

        Assert.Equal(IdsSeverity.Warning, finding.Severity);
        Assert.Contains("PPTP", finding.Title);
    }

    [Fact]
    public void VpnTunnel_WifiCalling_IsNotAVpn()
    {
        var rows = new[] { Conn("80.187.1.1", 4500, proto: "UDP", app: "IPSec VPN", domain: "epdg.epc.mnc001.mcc262.pub.3gppnetwork.org") };

        Assert.DoesNotContain(Evaluate(rows), f => f.RuleId == "vpn-tunnel");
    }

    [Fact]
    public void RemoteDesktop_AnyDesk_IsInfo()
    {
        var finding = Assert.Single(Evaluate([Conn("195.181.174.1", 443, app: "AnyDesk", domain: "relay-1.net.anydesk.com")]), f => f.RuleId == "remote-desktop");

        Assert.Equal(IdsSeverity.Info, finding.Severity);
    }

    [Fact]
    public void RemoteDesktop_IcmpToAHoster_IsNotASession()
    {
        Assert.DoesNotContain(Evaluate([Conn("144.208.192.250", null, proto: "ICMP", app: "TeamViewer")]), f => f.RuleId == "remote-desktop");
    }

    [Fact]
    public void PortForward_InboundService_IsReported_RiskyAndVpnPortsAreLeftToTheirRules()
    {
        var findings = Evaluate([
            Conn("8.8.8.8", 8443, inbound: true, app: "Unknown"),
            Conn("8.8.4.4", 8443, inbound: true, app: "Unknown"),
            Conn("8.8.8.8", 3389, inbound: true),
            Conn("8.8.8.8", 51820, proto: "UDP", inbound: true, app: "WireGuard"),
            Conn("2600:1f18::1", null, proto: "ICMPV6", client: "2a00:6020::10", inbound: true, app: "ICMP"),
        ]);

        var forward = Assert.Single(findings, f => f.RuleId == "port-forward");
        Assert.Equal(8443, forward.Port);
        Assert.Equal(2, forward.Metric);
        Assert.Contains(findings, f => f.RuleId == "vpn-tunnel" && f.Title.Contains("reachable"));
    }
}
