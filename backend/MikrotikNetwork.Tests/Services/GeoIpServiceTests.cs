using Microsoft.Extensions.Configuration;
using Microsoft.Extensions.Logging;
using Moq;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class GeoIpServiceTests
{
    private GeoIpService CreateService(string? mmdbPath = null)
    {
        var config = new ConfigurationBuilder()
            .AddInMemoryCollection(new Dictionary<string, string?>
            {
                ["GeoIp:MmdbPath"] = mmdbPath ?? "/nonexistent/path.mmdb"
            })
            .Build();
        var logger = Mock.Of<ILogger<GeoIpService>>();
        return new GeoIpService(config, logger);
    }

    [Fact]
    public void IsAvailable_NoDatabase_ReturnsFalse()
    {
        var service = CreateService();
        Assert.False(service.IsAvailable);
    }

    [Fact]
    public void Lookup_NoDatabase_ReturnsNull()
    {
        var service = CreateService();
        var result = service.Lookup("8.8.8.8");
        Assert.Null(result);
    }

    [Fact]
    public void Lookup_InvalidIp_ReturnsNull()
    {
        var service = CreateService();
        var result = service.Lookup("not-an-ip");
        Assert.Null(result);
    }

    [Theory]
    [InlineData("10.0.0.1")]
    [InlineData("10.255.255.255")]
    [InlineData("172.16.0.1")]
    [InlineData("172.31.255.255")]
    [InlineData("192.168.0.1")]
    [InlineData("192.168.1.100")]
    [InlineData("127.0.0.1")]
    [InlineData("169.254.1.1")]
    public void Lookup_PrivateIpv4_ReturnsNull(string ip)
    {
        var service = CreateService();
        var result = service.Lookup(ip);
        Assert.Null(result);
    }

    [Theory]
    [InlineData("::1")]
    [InlineData("fe80::1")]
    [InlineData("fec0::1")]
    public void Lookup_PrivateIpv6_ReturnsNull(string ip)
    {
        var service = CreateService();
        var result = service.Lookup(ip);
        Assert.Null(result);
    }

    [Fact]
    public void Lookup_EmptyString_ReturnsNull()
    {
        var service = CreateService();
        var result = service.Lookup("");
        Assert.Null(result);
    }

    [Fact]
    public void ReloadDatabase_NoFile_StaysUnavailable()
    {
        var service = CreateService();
        service.ReloadDatabase();
        Assert.False(service.IsAvailable);
    }

    [Fact]
    public void Dispose_DoesNotThrow()
    {
        var service = CreateService();
        service.Dispose();
    }
}
