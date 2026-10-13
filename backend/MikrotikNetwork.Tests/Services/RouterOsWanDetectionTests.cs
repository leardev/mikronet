using MikrotikNetwork.Api.Services.Polling;

namespace MikrotikNetwork.Tests.Services;

public class RouterOsWanDetectionTests
{
    private static Dictionary<string, string> Row(params (string Key, string Value)[] fields) =>
        fields.ToDictionary(f => f.Key, f => f.Value);

    private static HashSet<string> Detect(
        Dictionary<string, string>[]? routes = null,
        Dictionary<string, string>[]? routes6 = null,
        Dictionary<string, string>[]? dhcpClients = null,
        Dictionary<string, string>[]? pppoe = null,
        Dictionary<string, string>[]? dhcpServers = null) =>
        RouterOsPoller.DetectWanInterfaces(routes ?? [], routes6 ?? [], dhcpClients ?? [], pppoe ?? [], dhcpServers ?? []);

    [Fact]
    public void RouterOs7DefaultRoute_UsesTheInterfaceFromImmediateGw()
    {
        // The production case: fibre uplink with no WAN interface list configured
        var wan = Detect(routes:
        [
            Row(("dst-address", "0.0.0.0/0"), ("active", "true"), ("gateway", "100.87.0.1"), ("immediate-gw", "100.87.0.1%ether1-fibre"), ("routing-table", "main")),
            Row(("dst-address", "10.32.0.0/16"), ("active", "true"), ("immediate-gw", "bridge"), ("routing-table", "main")),
        ]);

        Assert.Equal(["ether1-fibre"], wan);
    }

    [Fact]
    public void Ipv6DefaultRoute_AndDhcpClients_AreWan()
    {
        var wan = Detect(
            routes6: [Row(("dst-address", "::/0"), ("active", "true"), ("gateway", "fe80::ff:fe02:702%ether1-fibre"))],
            dhcpClients: [Row(("interface", "ether2-lte"), ("status", "bound")), Row(("interface", "ether3"), ("disabled", "true"))]);

        Assert.Equal(new HashSet<string> { "ether1-fibre", "ether2-lte" }, wan);
    }

    [Fact]
    public void Pppoe_CountsTheTunnelAndThePortItRunsOver()
    {
        var wan = Detect(
            routes: [Row(("dst-address", "0.0.0.0/0"), ("active", "true"), ("gateway", "pppoe-out1"))],
            pppoe: [Row(("name", "pppoe-out1"), ("interface", "ether1"))]);

        Assert.Equal(new HashSet<string> { "pppoe-out1", "ether1" }, wan);
    }

    [Fact]
    public void InactiveAndPolicyRoutes_AreIgnored()
    {
        var wan = Detect(routes:
        [
            Row(("dst-address", "0.0.0.0/0"), ("active", "false"), ("immediate-gw", "1.2.3.4%ether9")),
            Row(("dst-address", "0.0.0.0/0"), ("active", "true"), ("immediate-gw", "10.9.0.1%wg-vpn"), ("routing-table", "via-vpn")),
        ]);

        Assert.Empty(wan);
    }

    [Fact]
    public void AnInterfaceServingDhcp_IsNeverWan()
    {
        // An access point reaches its gateway over the same bridge it serves clients on
        var wan = Detect(
            routes: [Row(("dst-address", "0.0.0.0/0"), ("active", "true"), ("immediate-gw", "10.32.0.1%bridge"))],
            dhcpServers: [Row(("interface", "bridge"), ("name", "lan"))]);

        Assert.Empty(wan);
    }
}
