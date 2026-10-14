using MikrotikNetwork.Api.Services.Polling;

namespace MikrotikNetwork.Tests.Services;

public class RouterOsDhcpLeaseTests
{
    private static Dictionary<string, string> Row(params (string Key, string Value)[] fields) =>
        fields.ToDictionary(f => f.Key, f => f.Value);

    [Fact]
    public void HostNameAndVendorClass_AreKeyedByUppercaseMac()
    {
        var result = RouterOsPoller.ParseDhcpLeases(
        [
            Row(("mac-address", "aa:bb:cc:dd:ee:ff"), ("host-name", "pixel-8"), ("class-id", "android-dhcp-14"), ("status", "bound")),
        ]);

        Assert.Equal("pixel-8", result.Hostnames["AA:BB:CC:DD:EE:FF"]);
        Assert.Equal("android-dhcp-14", result.VendorClasses["AA:BB:CC:DD:EE:FF"]);
    }

    [Fact]
    public void MissingHostName_FallsBackToLeaseComment()
    {
        // Phones on a private Wi-Fi address often send no host-name; the admin's comment names them
        var result = RouterOsPoller.ParseDhcpLeases(
        [
            Row(("mac-address", "02:2A:00:60:20:4E"), ("comment", "Kitchen tablet"), ("status", "bound")),
        ]);

        Assert.Equal("Kitchen tablet", result.Hostnames["02:2A:00:60:20:4E"]);
    }

    [Fact]
    public void VendorClassAlone_IsStillCaptured()
    {
        var result = RouterOsPoller.ParseDhcpLeases(
        [
            Row(("mac-address", "02:2A:00:60:20:4E"), ("class-id", "android-dhcp-15"), ("status", "bound")),
        ]);

        Assert.Empty(result.Hostnames);
        Assert.Equal("android-dhcp-15", result.VendorClasses["02:2A:00:60:20:4E"]);
    }

    [Fact]
    public void BoundLease_WinsOverStaticReservation()
    {
        var result = RouterOsPoller.ParseDhcpLeases(
        [
            Row(("mac-address", "AA:BB:CC:00:00:01"), ("host-name", "bound-host"), ("class-id", "MSFT 5.0"), ("status", "bound")),
            Row(("mac-address", "AA:BB:CC:00:00:01"), ("host-name", "old-host"), ("class-id", "udhcp 1.36"), ("status", "waiting")),
        ]);

        Assert.Equal("bound-host", result.Hostnames["AA:BB:CC:00:00:01"]);
        Assert.Equal("MSFT 5.0", result.VendorClasses["AA:BB:CC:00:00:01"]);
    }

    [Fact]
    public void NamelessBoundLease_IsRecordedAsBound()
    {
        // Another laptop on a shared docking station that sends no host-name: the old name must not stick
        var result = RouterOsPoller.ParseDhcpLeases(
        [
            Row(("mac-address", "dd:dd:dd:00:00:02"), ("status", "bound")),
        ]);

        Assert.Empty(result.Hostnames);
        Assert.Contains("DD:DD:DD:00:00:02", result.BoundMacs);
    }

    [Fact]
    public void BlankValues_AreIgnored()
    {
        var result = RouterOsPoller.ParseDhcpLeases(
        [
            Row(("mac-address", "AA:BB:CC:00:00:02"), ("host-name", "  "), ("class-id", ""), ("comment", "")),
        ]);

        Assert.Empty(result.Hostnames);
        Assert.Empty(result.VendorClasses);
        Assert.Empty(result.BoundMacs);
    }
}
