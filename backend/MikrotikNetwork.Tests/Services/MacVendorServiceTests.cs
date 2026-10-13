using Microsoft.Extensions.Logging;
using Moq;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class MacVendorServiceTests
{
    private MacVendorService CreateService()
    {
        var logger = Mock.Of<ILogger<MacVendorService>>();
        var httpFactory = Mock.Of<IHttpClientFactory>();
        return new MacVendorService(logger, httpFactory);
    }

    [Fact]
    public void Lookup_NullMac_ReturnsNull()
    {
        var service = CreateService();
        var result = service.Lookup(null);
        Assert.Null(result);
    }

    [Fact]
    public void Lookup_EmptyMac_ReturnsNull()
    {
        var service = CreateService();
        var result = service.Lookup("");
        Assert.Null(result);
    }

    [Fact]
    public void Lookup_ShortMac_ReturnsNull()
    {
        var service = CreateService();
        var result = service.Lookup("00:11");
        Assert.Null(result);
    }

    [Theory]
    [InlineData("00:03:93:AA:BB:CC", "Apple")]
    [InlineData("00:05:02:11:22:33", "Apple")]
    [InlineData("00:0C:42:AB:CD:EF", "Mikrotik")]
    [InlineData("2C:C8:1B:11:22:33", "Mikrotik")]
    [InlineData("00:09:18:11:22:33", "Samsung")]
    [InlineData("00:15:6D:AA:BB:CC", "Ubiquiti")]
    [InlineData("00:23:CD:11:22:33", "TP-Link")]
    public void Lookup_BuiltInVendors_ReturnsVendor(string mac, string expectedVendor)
    {
        var service = CreateService();
        var result = service.Lookup(mac);
        Assert.Equal(expectedVendor, result);
    }

    [Fact]
    public void Lookup_CaseInsensitive()
    {
        var service = CreateService();
        var upper = service.Lookup("00:03:93:AA:BB:CC");
        var lower = service.Lookup("00:03:93:aa:bb:cc");
        Assert.Equal(upper, lower);
    }

    [Fact]
    public void Lookup_UnknownMac_ReturnsNull()
    {
        var service = CreateService();
        var result = service.Lookup("FF:FF:FF:AA:BB:CC");
        Assert.Null(result);
    }

    [Theory]
    [InlineData("00:03:FF:11:22:33", "Microsoft")]
    [InlineData("C8:5B:76:11:22:33", "Xbox")]
    [InlineData("04:5D:4B:11:22:33", "Sony PlayStation")]
    [InlineData("00:09:BF:11:22:33", "Nintendo")]
    [InlineData("08:9E:08:11:22:33", "Google Nest")]
    [InlineData("34:D2:70:11:22:33", "Amazon Echo")]
    [InlineData("00:0E:58:11:22:33", "Sonos")]
    [InlineData("08:05:81:11:22:33", "Roku")]
    public void Lookup_BuiltInSpecialVendors(string mac, string expected)
    {
        var service = CreateService();
        var result = service.Lookup(mac);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData("02:2A:00:60:20:4E", true)]  // randomized private Wi-Fi address
    [InlineData("DA:A1:19:00:00:01", true)]
    [InlineData("3e:22:fb:00:00:01", true)]
    [InlineData("00:0C:42:12:34:56", false)] // Mikrotik OUI
    [InlineData("B8:27:EB:00:00:01", false)]
    [InlineData("03:00:00:00:00:01", false)] // multicast, not a host
    [InlineData("", false)]
    [InlineData(null, false)]
    [InlineData("zz:00:00:00:00:00", false)]
    public void IsLocallyAdministered_DetectsRandomizedMacs(string? mac, bool expected)
    {
        Assert.Equal(expected, MacVendorService.IsLocallyAdministered(mac));
    }
}
