using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.DataProtection;
using Microsoft.Extensions.Caching.Memory;
using Microsoft.Extensions.Configuration;
using Microsoft.Extensions.Logging.Abstractions;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Controllers;

public class DnsControllerTests
{
    private static Device CreateTestDevice() => new()
    {
        Id = Guid.NewGuid(),
        Name = "test-router",
        Host = "192.168.1.1",
        Port = 8728,
        Username = "admin",
        EncryptedPassword = "",
        DeviceType = DeviceType.RouterOsRouter,
    };

    [Fact]
    public async Task ClientNames_IncludesNeighborIdentity_ForLinkLocalIpv6()
    {
        var db = TestDbContextFactory.Create();
        var device = CreateTestDevice();
        db.Devices.Add(device);
        db.TopologyLinks.Add(new TopologyLink
        {
            DeviceId = device.Id,
            LocalInterface = "ether5",
            RemoteIdentity = "Living-Room-TV",
            RemoteIp = "fe80::d5:103c:440e:809d",
            LastSeenAt = DateTime.UtcNow,
        });
        await db.SaveChangesAsync();

        var controller = CreateController(db);
        var result = await controller.ClientNames();

        var ok = Assert.IsType<OkObjectResult>(result.Result);
        var map = Assert.IsType<Dictionary<string, string>>(ok.Value);
        Assert.True(map.TryGetValue("fe80::d5:103c:440e:809d", out var name));
        Assert.Equal("Living-Room-TV", name);
    }

    [Fact]
    public async Task ClientNames_NormalizesScopedIpv6Address_FromNeighbor()
    {
        var db = TestDbContextFactory.Create();
        var device = CreateTestDevice();
        db.Devices.Add(device);
        db.TopologyLinks.Add(new TopologyLink
        {
            DeviceId = device.Id,
            LocalInterface = "bridge",
            RemoteIdentity = "Desktop-PC",
            RemoteIp = "fe80::abcd%bridge",
            LastSeenAt = DateTime.UtcNow,
        });
        await db.SaveChangesAsync();

        var controller = CreateController(db);
        var result = await controller.ClientNames();

        var ok = Assert.IsType<OkObjectResult>(result.Result);
        var map = Assert.IsType<Dictionary<string, string>>(ok.Value);
        Assert.True(map.TryGetValue("fe80::abcd", out var name));
        Assert.Equal("Desktop-PC", name);
    }

    [Fact]
    public async Task ClientNames_PrefersClientTableName_OverNeighborIdentity()
    {
        var db = TestDbContextFactory.Create();
        var device = CreateTestDevice();
        db.Devices.Add(device);
        db.Clients.Add(new Client
        {
            MacAddress = "AA:BB:CC:DD:EE:FF",
            LinkLocalIpv6 = "fe80::1",
            DisplayName = "Known-Client",
            IsConnected = true,
            LastSeenAt = DateTime.UtcNow,
        });
        db.TopologyLinks.Add(new TopologyLink
        {
            DeviceId = device.Id,
            LocalInterface = "ether2",
            RemoteIdentity = "Neighbor-Name",
            RemoteIp = "fe80::1",
            LastSeenAt = DateTime.UtcNow,
        });
        await db.SaveChangesAsync();

        var controller = CreateController(db);
        var result = await controller.ClientNames();

        var ok = Assert.IsType<OkObjectResult>(result.Result);
        var map = Assert.IsType<Dictionary<string, string>>(ok.Value);
        Assert.True(map.TryGetValue("fe80::1", out var name));
        Assert.Equal("Known-Client", name);
    }

    private static DnsController CreateController(MikrotikNetwork.Api.Data.AppDbContext db)
    {
        var config = new ConfigurationBuilder().AddInMemoryCollection().Build();
        var geoIp = new GeoIpService(config, NullLogger<GeoIpService>.Instance);
        var cache = new MemoryCache(new MemoryCacheOptions());
        var dataProtectionProvider = DataProtectionProvider.Create("DnsControllerTests");
        var credentials = new CredentialProtectionService(dataProtectionProvider);
        return new DnsController(db, geoIp, cache, credentials, NullLogger<DnsController>.Instance);
    }
}
