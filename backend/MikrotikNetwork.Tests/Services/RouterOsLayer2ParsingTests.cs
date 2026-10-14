using MikrotikNetwork.Api.Services.Polling;

namespace MikrotikNetwork.Tests.Services;

/// <summary>Row shapes mirror real RouterOS 7.24 output from a CCR gateway and a CRS switch.</summary>
public class RouterOsLayer2ParsingTests
{
    private static readonly Dictionary<string, string> GatewayInterfaceTypes = new(StringComparer.OrdinalIgnoreCase)
    {
        ["sfp-sfpplus1"] = "ether",
        ["sfp-sfpplus11"] = "ether",
        ["sfp-sfpplus12"] = "ether",
        ["bonding-sw01"] = "bond",
        ["bridge-vlan"] = "bridge",
        ["vlan100-management"] = "vlan",
        ["wg-aap"] = "wg",
    };

    private static readonly Dictionary<string, string> SwitchInterfaceTypes = new(StringComparer.OrdinalIgnoreCase)
    {
        ["ether3-ap01"] = "ether",
        ["sfp-sfpplus1"] = "ether",
        ["bonding-gw01"] = "bond",
        ["bridge"] = "bridge",
        ["vlan100-management"] = "vlan",
    };

    [Fact]
    public void ParseNeighbors_MergesLacpMembersAndVlanRowsIntoOneLink()
    {
        var rows = new List<Dictionary<string, string>>
        {
            new()
            {
                ["interface"] = "sfp-sfpplus11,bonding-sw01,bridge-vlan", ["address"] = "fe80::7a9a:18ff:fed5:719e",
                ["mac-address"] = "78:9A:18:D5:71:A6", ["identity"] = "sw01.example.com", ["platform"] = "MikroTik",
                ["interface-name"] = "bridge/bonding-gw01/sfp-sfpplus1",
            },
            new()
            {
                ["interface"] = "sfp-sfpplus12,bonding-sw01,bridge-vlan", ["address"] = "fe80::7a9a:18ff:fed5:719e",
                ["mac-address"] = "78:9A:18:D5:71:A7", ["identity"] = "sw01.example.com", ["platform"] = "MikroTik",
                ["interface-name"] = "bridge/bonding-gw01/sfp-sfpplus2",
            },
            new()
            {
                ["interface"] = "vlan100-management", ["address"] = "10.8.100.10", ["address4"] = "10.8.100.10",
                ["mac-address"] = "78:9A:18:D5:71:9E", ["identity"] = "sw01.example.com", ["platform"] = "MikroTik",
                ["interface-name"] = "vlan100-management",
            },
            new()
            {
                ["interface"] = "wg-aap", ["address"] = "10.5.250.25", ["address4"] = "10.5.250.25",
                ["identity"] = "gw01.other.example", ["platform"] = "MikroTik", ["interface-name"] = "wg-peer",
            },
        };

        var neighbors = RouterOsPoller.ParseNeighbors(rows, GatewayInterfaceTypes);

        Assert.Equal(2, neighbors.Count);
        var sw = Assert.Single(neighbors, n => n.RemoteIdentity == "sw01.example.com");
        Assert.Equal("bonding-sw01", sw.LocalInterface);
        Assert.Equal("bonding-gw01", sw.RemoteInterface);
        Assert.Equal("10.8.100.10", sw.RemoteIp);
        var vpn = Assert.Single(neighbors, n => n.RemoteIdentity == "gw01.other.example");
        Assert.Equal("wg-aap", vpn.LocalInterface);
    }

    [Fact]
    public void ParseNeighbors_BridgedPort_UsesPhysicalPortAndCleansPlatform()
    {
        var rows = new List<Dictionary<string, string>>
        {
            new()
            {
                ["interface"] = "ether3-ap01,bridge", ["address"] = "10.8.100.11", ["address4"] = "10.8.100.11",
                ["mac-address"] = "a8:9c:6c:d0:57:3c", ["identity"] = "FirstFloor", ["platform"] = "U7-Lite,",
                ["interface-name"] = "eth0",
            },
        };

        var ap = Assert.Single(RouterOsPoller.ParseNeighbors(rows, SwitchInterfaceTypes));

        Assert.Equal("ether3-ap01", ap.LocalInterface);
        Assert.Equal("eth0", ap.RemoteInterface);
        Assert.Equal("U7-Lite", ap.RemotePlatform);
        Assert.Equal("A8:9C:6C:D0:57:3C", ap.RemoteMac);
    }

    [Fact]
    public void ParseNeighbors_WithoutInterfaceTypes_FallsBackToChainShape()
    {
        var rows = new List<Dictionary<string, string>>
        {
            new() { ["interface"] = "sfp-sfpplus1,bonding-gw01,bridge", ["identity"] = "gw01", ["mac-address"] = "D0:EA:11:C5:BD:86" },
            new() { ["interface"] = "vlan100-management", ["identity"] = "gw01", ["address4"] = "10.8.100.1" },
        };

        var gw = Assert.Single(RouterOsPoller.ParseNeighbors(rows, new Dictionary<string, string>()));

        Assert.Equal("bonding-gw01", gw.LocalInterface);
        Assert.Equal("10.8.100.1", gw.RemoteIp);
    }

    [Fact]
    public void ParseBridgeHosts_KeepsLearnedUnicastMacsPerPortAndVlan()
    {
        var rows = new List<Dictionary<string, string>>
        {
            new() { ["mac-address"] = "78:9A:18:D5:71:9E", ["on-interface"] = "bridge", ["local"] = "true" },
            new() { ["mac-address"] = "bc:24:11:11:ed:f8", ["vid"] = "10", ["on-interface"] = "sfp-sfpplus10-pve01", ["interface"] = "sfp-sfpplus10-pve01" },
            new() { ["mac-address"] = "01:00:5E:00:00:FB", ["vid"] = "150", ["on-interface"] = "ether3-ap01" },
            new() { ["mac-address"] = "98:03:9B:7E:C3:F0", ["vid"] = "100", ["on-interface"] = "bonding-nas01" },
            new() { ["mac-address"] = "98:03:9B:7E:C3:F0", ["vid"] = "100", ["on-interface"] = "bonding-nas01" },
        };

        var hosts = RouterOsPoller.ParseBridgeHosts(rows);

        Assert.Equal(
            [new PolledBridgeHost("BC:24:11:11:ED:F8", "sfp-sfpplus10-pve01", 10), new PolledBridgeHost("98:03:9B:7E:C3:F0", "bonding-nas01", 100)],
            hosts);
    }

    [Fact]
    public void ParseVlans_MergesBridgeTableWithVlanInterfaces()
    {
        var bridgeVlans = new List<Dictionary<string, string>>
        {
            new() { ["bridge"] = "bridge-vlan", ["vlan-ids"] = "10", ["current-tagged"] = "sfp-sfpplus10-pve01,bonding-sw01,bonding-nas01", ["current-untagged"] = "" },
            new() { ["bridge"] = "bridge-vlan", ["vlan-ids"] = "150-151", ["tagged"] = "bridge-vlan,bonding-sw01", ["untagged"] = "ether4" },
            new() { ["bridge"] = "bridge-vlan", ["vlan-ids"] = "1", ["dynamic"] = "true", ["current-untagged"] = "bridge-vlan,bonding-sw01" },
        };
        var vlanInterfaces = new List<Dictionary<string, string>>
        {
            new() { ["name"] = "vlan7-fiber", ["vlan-id"] = "7", ["interface"] = "sfp-sfpplus1" },
            new() { ["name"] = "vlan10-kubernetes", ["vlan-id"] = "10", ["interface"] = "bridge-vlan" },
            new() { ["name"] = "vlan150-iot", ["vlan-id"] = "150", ["interface"] = "bridge-vlan" },
        };
        var types = new Dictionary<string, string> { ["bridge-vlan"] = "bridge", ["sfp-sfpplus1"] = "ether" };

        var vlans = RouterOsPoller.ParseVlans(bridgeVlans, vlanInterfaces, types);

        Assert.Equal([7, 10, 150, 151], vlans.Select(v => v.VlanId));
        var wan = vlans[0];
        Assert.Equal("vlan7-fiber", wan.Name);
        Assert.Equal(["sfp-sfpplus1"], wan.TaggedPorts);
        Assert.Equal(["bonding-nas01", "bonding-sw01", "sfp-sfpplus10-pve01"], vlans[1].TaggedPorts);
        Assert.Equal("vlan150-iot", vlans[2].Name);
        Assert.Equal(["bonding-sw01"], vlans[2].TaggedPorts);
        Assert.Equal(["ether4"], vlans[2].UntaggedPorts);
        Assert.Null(vlans[3].Name);
    }
}
