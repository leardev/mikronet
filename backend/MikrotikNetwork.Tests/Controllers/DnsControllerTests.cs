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

    [Fact]
    public async Task TopClients_ComputesDistinctDomainCountAndTotal_AcrossOverlappingDomains()
    {
        var db = TestDbContextFactory.Create();
        var now = DateTime.UtcNow;
        // client A: 3 queries, 2 distinct domains (one repeated)
        db.DnsQueries.AddRange(
            new DnsQuery { ClientIp = "10.0.0.1", Domain = "a.example.com", QueryType = "A", Timestamp = now.AddMinutes(-30) },
            new DnsQuery { ClientIp = "10.0.0.1", Domain = "a.example.com", QueryType = "A", Timestamp = now.AddMinutes(-20) },
            new DnsQuery { ClientIp = "10.0.0.1", Domain = "b.example.com", QueryType = "A", Timestamp = now.AddMinutes(-10) },
            // client B: 1 query, 1 distinct domain
            new DnsQuery { ClientIp = "10.0.0.2", Domain = "c.example.com", QueryType = "AAAA", Timestamp = now.AddMinutes(-5) });
        await db.SaveChangesAsync();

        var controller = CreateController(db);
        var result = await controller.TopClients(hours: 1, page: 1, pageSize: 20);

        var ok = Assert.IsType<OkObjectResult>(result.Result);
        var page = Assert.IsType<Api.Dtos.DnsPagedResult<Api.Dtos.DnsTopClientDto>>(ok.Value);
        Assert.Equal(2, page.TotalCount);
        Assert.Equal(2, page.Items.Count);

        var clientA = page.Items.Single(x => x.ClientIp == "10.0.0.1");
        Assert.Equal(3, clientA.QueryCount);
        Assert.Equal(2, clientA.DomainCount);

        var clientB = page.Items.Single(x => x.ClientIp == "10.0.0.2");
        Assert.Equal(1, clientB.QueryCount);
        Assert.Equal(1, clientB.DomainCount);
    }

    [Fact]
    public async Task TopDomains_ComputesDistinctClientCountAndTotal_AcrossOverlappingClients()
    {
        var db = TestDbContextFactory.Create();
        var now = DateTime.UtcNow;
        // domain X: 3 queries from 2 distinct clients (one repeated)
        db.DnsQueries.AddRange(
            new DnsQuery { ClientIp = "10.0.0.1", Domain = "x.example.com", QueryType = "A", Timestamp = now.AddMinutes(-30) },
            new DnsQuery { ClientIp = "10.0.0.1", Domain = "x.example.com", QueryType = "A", Timestamp = now.AddMinutes(-20) },
            new DnsQuery { ClientIp = "10.0.0.2", Domain = "x.example.com", QueryType = "A", Timestamp = now.AddMinutes(-10) },
            // domain Y: 1 query, 1 distinct client
            new DnsQuery { ClientIp = "10.0.0.3", Domain = "y.example.com", QueryType = "AAAA", Timestamp = now.AddMinutes(-5) });
        await db.SaveChangesAsync();

        var controller = CreateController(db);
        var result = await controller.TopDomains(hours: 1, page: 1, pageSize: 50);

        var ok = Assert.IsType<OkObjectResult>(result.Result);
        var page = Assert.IsType<Api.Dtos.DnsPagedResult<Api.Dtos.DnsTopDomainDto>>(ok.Value);
        Assert.Equal(2, page.TotalCount);
        Assert.Equal(2, page.Items.Count);

        var domainX = page.Items.Single(x => x.Domain == "x.example.com");
        Assert.Equal(3, domainX.QueryCount);
        Assert.Equal(2, domainX.ClientCount);

        var domainY = page.Items.Single(x => x.Domain == "y.example.com");
        Assert.Equal(1, domainY.QueryCount);
        Assert.Equal(1, domainY.ClientCount);
    }

    [Fact]
    public async Task ClientDomains_ReturnsTopQueryTypePerDomain_AndTotalQueryCountAcrossTypes()
    {
        var db = TestDbContextFactory.Create();
        var now = DateTime.UtcNow;
        // domain a.example.com: 2 A queries + 1 AAAA query for this client -> top type A, count 3
        db.DnsQueries.AddRange(
            new DnsQuery { ClientIp = "10.0.0.1", Domain = "a.example.com", QueryType = "A", Timestamp = now.AddMinutes(-30) },
            new DnsQuery { ClientIp = "10.0.0.1", Domain = "a.example.com", QueryType = "A", Timestamp = now.AddMinutes(-20) },
            new DnsQuery { ClientIp = "10.0.0.1", Domain = "a.example.com", QueryType = "AAAA", Timestamp = now.AddMinutes(-10) },
            // domain b.example.com: 1 query from a different client — must be excluded
            new DnsQuery { ClientIp = "10.0.0.2", Domain = "b.example.com", QueryType = "A", Timestamp = now.AddMinutes(-5) });
        await db.SaveChangesAsync();

        var controller = CreateController(db);
        var result = await controller.ClientDomains(client: "10.0.0.1", hours: 1, pageSize: 50);

        var ok = Assert.IsType<OkObjectResult>(result.Result);
        var items = Assert.IsAssignableFrom<IReadOnlyList<Api.Dtos.DnsClientDomainDto>>(ok.Value);
        var domain = Assert.Single(items);
        Assert.Equal("a.example.com", domain.Domain);
        Assert.Equal(3, domain.QueryCount);
        Assert.Equal("A", domain.TopQueryType);
    }

    [Fact]
    public async Task TopClients_MergesEveryAddressOfADevice_IntoOneRow()
    {
        var db = TestDbContextFactory.Create();
        var now = DateTime.UtcNow;
        db.Clients.Add(new Client
        {
            MacAddress = "aa:bb:cc:dd:ee:01",
            IpAddress = "10.32.0.21",
            Ipv6Address = "2a00:6020::21,2a00:6020::beef",
            LinkLocalIpv6 = "fe80::14c2:ec69:d03:42e7",
            DisplayName = "MacBook",
        });
        db.DnsQueries.AddRange(
            new DnsQuery { ClientIp = "fe80::14c2:ec69:d03:42e7", Domain = "a.example.com", QueryType = "AAAA", Timestamp = now.AddMinutes(-5) },
            new DnsQuery { ClientIp = "fe80::14c2:ec69:d03:42e7", Domain = "b.example.com", QueryType = "AAAA", Timestamp = now.AddMinutes(-4) },
            new DnsQuery { ClientIp = "fe80::14c2:ec69:d03:42e7", Domain = "b.example.com", QueryType = "A", Timestamp = now.AddMinutes(-3) },
            new DnsQuery { ClientIp = "10.32.0.21", Domain = "a.example.com", QueryType = "A", Timestamp = now.AddMinutes(-2) },
            new DnsQuery { ClientIp = "2a00:6020::beef", Domain = "c.example.com", QueryType = "A", Timestamp = now.AddMinutes(-1) },
            // An address no client owns stays its own row
            new DnsQuery { ClientIp = "10.5.250.5", Domain = "d.example.com", QueryType = "A", Timestamp = now.AddMinutes(-1) });
        await db.SaveChangesAsync();

        var result = await CreateController(db).TopClients(hours: 1, page: 1, pageSize: 20);

        var page = Assert.IsType<Api.Dtos.DnsPagedResult<Api.Dtos.DnsTopClientDto>>(Assert.IsType<OkObjectResult>(result.Result).Value);
        Assert.Equal(2, page.TotalCount);
        var device = page.Items[0];
        Assert.Equal("10.32.0.21", device.ClientIp); // the device's IPv4 leads even though fe80:: queried more
        Assert.Equal(5, device.QueryCount);
        Assert.Equal(3, device.DomainCount); // a, b, c: the union, not 2 + 1 + 1
        Assert.Equal(["10.32.0.21", "fe80::14c2:ec69:d03:42e7", "2a00:6020::beef"], device.Addresses);

        var stranger = page.Items[1];
        Assert.Equal("10.5.250.5", stranger.ClientIp);
        Assert.Equal(["10.5.250.5"], stranger.Addresses);
    }

    [Fact]
    public async Task TopClients_PagesAfterMerging()
    {
        var db = TestDbContextFactory.Create();
        var now = DateTime.UtcNow;
        for (var i = 1; i <= 3; i++)
            for (var n = 0; n < i; n++)
                db.DnsQueries.Add(new DnsQuery { ClientIp = $"10.0.0.{i}", Domain = "x.example.com", QueryType = "A", Timestamp = now.AddMinutes(-n - 1) });
        await db.SaveChangesAsync();

        var result = await CreateController(db).TopClients(hours: 1, page: 2, pageSize: 2);

        var page = Assert.IsType<Api.Dtos.DnsPagedResult<Api.Dtos.DnsTopClientDto>>(Assert.IsType<OkObjectResult>(result.Result).Value);
        Assert.Equal(3, page.TotalCount);
        Assert.Equal("10.0.0.1", Assert.Single(page.Items).ClientIp);
    }

    [Fact]
    public async Task DrillDowns_AcceptAllAddressesOfAMergedDevice()
    {
        var db = TestDbContextFactory.Create();
        var now = DateTime.UtcNow;
        db.DnsQueries.AddRange(
            new DnsQuery { ClientIp = "10.0.0.1", Domain = "a.example.com", QueryType = "A", Timestamp = now.AddMinutes(-3) },
            new DnsQuery { ClientIp = "fe80::1", Domain = "a.example.com", QueryType = "AAAA", Timestamp = now.AddMinutes(-2) },
            new DnsQuery { ClientIp = "fe80::1", Domain = "b.example.com", QueryType = "AAAA", Timestamp = now.AddMinutes(-1) },
            new DnsQuery { ClientIp = "10.0.0.9", Domain = "z.example.com", QueryType = "A", Timestamp = now.AddMinutes(-1) });
        await db.SaveChangesAsync();
        var controller = CreateController(db);

        var domainsResult = await controller.ClientDomains(client: "10.0.0.1,fe80::1", hours: 1, pageSize: 50);
        var domains = Assert.IsAssignableFrom<IReadOnlyList<Api.Dtos.DnsClientDomainDto>>(Assert.IsType<OkObjectResult>(domainsResult.Result).Value);
        Assert.Equal(["a.example.com", "b.example.com"], domains.Select(d => d.Domain).ToArray());
        Assert.Equal(2, domains[0].QueryCount);

        var queriesResult = await controller.Queries(hours: 1, page: 1, pageSize: 50, client: "10.0.0.1, fe80::1");
        var queries = Assert.IsType<Api.Dtos.DnsPagedResult<Api.Dtos.DnsQueryDto>>(Assert.IsType<OkObjectResult>(queriesResult.Result).Value);
        Assert.Equal(3, queries.TotalCount);
    }

    private static DnsController CreateController(MikrotikNetwork.Api.Data.AppDbContext db)
    {
        var config = new ConfigurationBuilder().AddInMemoryCollection().Build();
        var geoIp = new GeoIpService(config, NullLogger<GeoIpService>.Instance);
        var cache = new MemoryCache(new MemoryCacheOptions());
        var dataProtectionProvider = DataProtectionProvider.Create("DnsControllerTests");
        var credentials = new CredentialProtectionService(dataProtectionProvider);
        return new DnsController(db, geoIp, cache, credentials, ClientDirectory.For(db), NullLogger<DnsController>.Instance);
    }
}
