using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class NetworkHelpersTests
{
    [Theory]
    [InlineData("169.254.1.1", true)]
    [InlineData("169.254.0.0", true)]
    [InlineData("169.254.255.255", true)]
    [InlineData("192.168.1.1", false)]
    [InlineData("10.0.0.1", false)]
    [InlineData("fe80::1", true)]
    [InlineData("fe80::abcd:1234", true)]
    [InlineData("2001:db8::1", false)]
    [InlineData("::1", false)]
    [InlineData("not-an-ip", false)]
    [InlineData("", false)]
    public void IsLinkLocalIp_DetectsCorrectly(string ip, bool expected)
    {
        Assert.Equal(expected, NetworkHelpers.IsLinkLocalIp(ip));
    }

    [Theory]
    [InlineData("02:00:00:00:00:01", true)]   // locally administered (bit 1 set)
    [InlineData("06:AA:BB:CC:DD:EE", true)]   // locally administered
    [InlineData("0A:00:00:00:00:01", true)]   // locally administered
    [InlineData("00:11:22:33:44:55", false)]  // universally administered
    [InlineData("04:00:00:00:00:01", false)]  // bit 2 set, not bit 1
    [InlineData("A4:83:E7:12:34:56", false)]  // typical real NIC
    [InlineData("02-00-00-00-00-01", true)]   // dash separator
    [InlineData("00-11-22-33-44-55", false)]  // dash separator, universal
    [InlineData("", false)]
    [InlineData("X", false)]
    public void IsLocallyAdministeredMac_DetectsCorrectly(string mac, bool expected)
    {
        Assert.Equal(expected, NetworkHelpers.IsLocallyAdministeredMac(mac));
    }
}
