using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class ClientDirectoryTests
{
    private static readonly DateTime Now = new(2026, 10, 14, 12, 0, 0, DateTimeKind.Utc);

    private static ClientDirectoryRow Row(long id, string mac, string? ip = null, string? ip6 = null, string? name = null,
        bool connected = true, int minutesAgo = 0, string? displayName = null, string? linkLocal = null) =>
        new(id, mac, ip, ip6, linkLocal, displayName, name, "laptop", connected, Now.AddMinutes(-minutesAgo));

    [Fact]
    public void IpMovedToDockingStation_LiveOwnerWins()
    {
        // The laptop's Wi-Fi record still holds the address it had before docking
        var snapshot = ClientDirectorySnapshot.Build([
            Row(1, "AA:AA:AA:00:00:01", ip: "192.168.40.50", name: "laptop-wifi", connected: false, minutesAgo: 30),
            Row(2, "DD:DD:DD:00:00:02", ip: "192.168.40.50", name: "dock-desk-3"),
        ]);

        Assert.Equal("dock-desk-3", snapshot.FindIp("192.168.40.50")?.Name);
    }

    [Fact]
    public void BothOffline_MostRecentlySeenWins()
    {
        var snapshot = ClientDirectorySnapshot.Build([
            Row(1, "AA:AA:AA:00:00:01", ip: "192.168.40.50", name: "old", connected: false, minutesAgo: 600),
            Row(2, "BB:BB:BB:00:00:02", ip: "192.168.40.50", name: "new", connected: false, minutesAgo: 5),
        ]);

        Assert.Equal("new", snapshot.FindIp("192.168.40.50")?.Name);
    }

    [Fact]
    public void RealMac_BeatsPlaceholder_EvenWhenPlaceholderIsNewer()
    {
        var snapshot = ClientDirectorySnapshot.Build([
            Row(1, "02:00:C0:A8:28:32", ip: "192.168.40.50", name: "placeholder"),
            Row(2, "DD:DD:DD:00:00:02", ip: "192.168.40.50", name: "real", minutesAgo: 1),
        ]);

        Assert.Equal("real", snapshot.FindIp("192.168.40.50")?.Name);
    }

    [Fact]
    public void Ipv4Ipv6AndLinkLocal_ShareTheMacsName()
    {
        var snapshot = ClientDirectorySnapshot.Build([
            Row(1, "dd:dd:dd:00:00:02", ip: "192.168.40.50", ip6: "2001:db8::1, 2001:DB8::abcd", linkLocal: "fe80::1",
                name: "dhcp-name", displayName: "Desk 3"),
        ]);

        Assert.Equal("Desk 3", snapshot.FindIp("192.168.40.50")?.Name);
        Assert.Equal("Desk 3", snapshot.FindIp("2001:db8:0::abcd")?.Name);
        Assert.Equal("Desk 3", snapshot.FindIp("fe80::1")?.Name);
        Assert.Equal("Desk 3", snapshot.FindMac("DD:DD:DD:00:00:02")?.Name);
    }

    [Fact]
    public void Resolve_PrefersMacOverAddress()
    {
        var snapshot = ClientDirectorySnapshot.Build([
            Row(1, "AA:AA:AA:00:00:01", ip: "192.168.40.50", name: "by-ip"),
            Row(2, "BB:BB:BB:00:00:02", ip: "192.168.40.60", name: "by-mac"),
        ]);

        Assert.Equal("by-mac", snapshot.Resolve("BB:BB:BB:00:00:02", "192.168.40.50")?.Name);
        Assert.Equal("by-ip", snapshot.Resolve(null, "192.168.40.50")?.Name);
    }

    [Fact]
    public void UnnamedClient_FallsBackToMac_AndSaysSo()
    {
        var c = ClientDirectorySnapshot.Build([Row(1, "aa:aa:aa:00:00:01", ip: "192.168.40.50")]).FindIp("192.168.40.50");

        Assert.Equal("AA:AA:AA:00:00:01", c?.Name);
        Assert.False(c?.HasName);
    }
}
