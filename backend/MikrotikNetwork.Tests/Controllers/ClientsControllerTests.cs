using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Controllers;

public class ClientsControllerTests
{
    private ClientsController CreateController(string? dbName = null)
    {
        var db = TestDbContextFactory.Create(dbName);
        return new ClientsController(db, ClientDirectory.For(db));
    }

    private static Client CreateClient(long id, string mac, string? ip = null, string? hostname = null, bool connected = true)
    {
        return new Client
        {
            Id = id,
            MacAddress = mac,
            IpAddress = ip ?? "192.168.1.100",
            Hostname = hostname ?? "test-host",
            Source = "Mikrotik",
            Icon = "unknown",
            IsConnected = connected,
            FirstSeenAt = DateTime.UtcNow.AddDays(-1),
            LastSeenAt = DateTime.UtcNow
        };
    }

    [Fact]
    public async Task GetAll_Empty_ReturnsEmptyList()
    {
        var controller = CreateController();
        var result = await controller.GetAll();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var clients = Assert.IsAssignableFrom<IReadOnlyList<ClientDto>>(okResult.Value);
        Assert.Empty(clients);
    }

    [Fact]
    public async Task GetAll_WithClients_ReturnsAll()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.AddRange(
            CreateClient(1, "AA:BB:CC:DD:EE:01", "192.168.1.1", "pc1"),
            CreateClient(2, "AA:BB:CC:DD:EE:02", "192.168.1.2", "pc2")
        );
        await db.SaveChangesAsync();

        var controller = new ClientsController(db, ClientDirectory.For(db));
        var result = await controller.GetAll();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var clients = Assert.IsAssignableFrom<IReadOnlyList<ClientDto>>(okResult.Value);
        Assert.Equal(2, clients.Count);
    }

    [Fact]
    public async Task GetAll_FlagsRandomizedMacs_ButNotPollerPlaceholders()
    {
        var db = TestDbContextFactory.Create();
        var privateMac = CreateClient(1, "02:2A:00:60:20:4E", "192.168.1.1");
        privateMac.DhcpVendorClass = "android-dhcp-14";
        db.Clients.AddRange(
            privateMac,
            CreateClient(2, "00:0C:42:12:34:56", "192.168.1.2"),
            CreateClient(3, "02:00:C0:A8:01:03", "192.168.1.3"), // synthetic IP-only client
            CreateClient(4, "02:FF:12:34:56:78", "192.168.1.4")  // router without a MAC
        );
        await db.SaveChangesAsync();

        var controller = new ClientsController(db, ClientDirectory.For(db));
        var result = await controller.GetAll();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var clients = Assert.IsAssignableFrom<IReadOnlyList<ClientDto>>(okResult.Value).ToDictionary(c => c.Id);

        Assert.True(clients[1].IsRandomizedMac);
        Assert.Equal("android-dhcp-14", clients[1].DhcpVendorClass);
        Assert.False(clients[2].IsRandomizedMac);
        Assert.False(clients[3].IsRandomizedMac);
        Assert.False(clients[4].IsRandomizedMac);
    }

    [Fact]
    public async Task GetAll_SearchByHostname_FiltersCorrectly()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.AddRange(
            CreateClient(1, "AA:BB:CC:DD:EE:01", "192.168.1.1", "gaming-pc"),
            CreateClient(2, "AA:BB:CC:DD:EE:02", "192.168.1.2", "work-laptop")
        );
        await db.SaveChangesAsync();

        var controller = new ClientsController(db, ClientDirectory.For(db));
        var result = await controller.GetAll(search: "gaming");
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var clients = Assert.IsAssignableFrom<IReadOnlyList<ClientDto>>(okResult.Value);
        Assert.Single(clients);
        Assert.Equal("gaming-pc", clients[0].Hostname);
    }

    [Fact]
    public async Task GetAll_SearchByIp_FiltersCorrectly()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.AddRange(
            CreateClient(1, "AA:BB:CC:DD:EE:01", "192.168.1.100", "host1"),
            CreateClient(2, "AA:BB:CC:DD:EE:02", "10.0.0.1", "host2")
        );
        await db.SaveChangesAsync();

        var controller = new ClientsController(db, ClientDirectory.For(db));
        var result = await controller.GetAll(search: "10.0.0");
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var clients = Assert.IsAssignableFrom<IReadOnlyList<ClientDto>>(okResult.Value);
        Assert.Single(clients);
    }

    [Fact]
    public async Task GetAll_SearchByMac_FiltersCorrectly()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.AddRange(
            CreateClient(1, "AA:BB:CC:DD:EE:01", "192.168.1.1"),
            CreateClient(2, "11:22:33:44:55:66", "192.168.1.2")
        );
        await db.SaveChangesAsync();

        var controller = new ClientsController(db, ClientDirectory.For(db));
        var result = await controller.GetAll(search: "11:22:33");
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var clients = Assert.IsAssignableFrom<IReadOnlyList<ClientDto>>(okResult.Value);
        Assert.Single(clients);
    }

    [Fact]
    public async Task GetAll_FilterBySource_FiltersCorrectly()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.Add(CreateClient(1, "AA:BB:CC:DD:EE:01"));
        var unifiClient = CreateClient(2, "AA:BB:CC:DD:EE:02");
        unifiClient.Source = "UniFi";
        db.Clients.Add(unifiClient);
        await db.SaveChangesAsync();

        var controller = new ClientsController(db, ClientDirectory.For(db));
        var result = await controller.GetAll(source: "Mikrotik");
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var clients = Assert.IsAssignableFrom<IReadOnlyList<ClientDto>>(okResult.Value);
        Assert.Single(clients);
    }

    [Fact]
    public async Task GetById_Exists_ReturnsClient()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.Add(CreateClient(42, "AA:BB:CC:DD:EE:01", "192.168.1.1", "my-pc"));
        await db.SaveChangesAsync();

        var controller = new ClientsController(db, ClientDirectory.For(db));
        var result = await controller.GetById(42);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var client = Assert.IsType<ClientDto>(okResult.Value);
        Assert.Equal("my-pc", client.Hostname);
    }

    [Fact]
    public async Task GetById_NotExists_Returns404()
    {
        var controller = CreateController();
        var result = await controller.GetById(999);
        Assert.IsType<NotFoundResult>(result.Result);
    }

    [Fact]
    public async Task Update_ValidIcon_UpdatesClient()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.Add(CreateClient(1, "AA:BB:CC:DD:EE:01"));
        await db.SaveChangesAsync();

        var controller = new ClientsController(db, ClientDirectory.For(db));
        var result = await controller.Update(1, new ClientUpdateDto("My PC", "laptop"));
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var client = Assert.IsType<ClientDto>(okResult.Value);
        Assert.Equal("My PC", client.DisplayName);
        Assert.Equal("laptop", client.Icon);
    }

    [Fact]
    public async Task Update_InvalidIcon_ReturnsBadRequest()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.Add(CreateClient(1, "AA:BB:CC:DD:EE:01"));
        await db.SaveChangesAsync();

        var controller = new ClientsController(db, ClientDirectory.For(db));
        var result = await controller.Update(1, new ClientUpdateDto(null, "invalid-icon"));
        Assert.IsType<BadRequestObjectResult>(result.Result);
    }

    [Fact]
    public async Task Update_NotFound_Returns404()
    {
        var controller = CreateController();
        var result = await controller.Update(999, new ClientUpdateDto("Name", "laptop"));
        Assert.IsType<NotFoundResult>(result.Result);
    }

    [Fact]
    public async Task GetIcons_ReturnsArray()
    {
        var controller = CreateController();
        var result = controller.GetIcons();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var icons = Assert.IsType<string[]>(okResult.Value);
        Assert.Contains("laptop", icons);
        Assert.Contains("phone", icons);
        Assert.Contains("router", icons);
        Assert.Contains("unknown", icons);
    }

    [Fact]
    public async Task GetSessions_ClientNotFound_Returns404()
    {
        var controller = CreateController();
        var result = await controller.GetSessions(999);
        Assert.IsType<NotFoundResult>(result.Result);
    }

    [Fact]
    public async Task GetSessions_ReturnsSessionsOrderedByDate()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.Add(CreateClient(1, "AA:BB:CC:DD:EE:01"));
        db.ClientSessions.AddRange(
            new ClientSession { Id = 1, ClientId = 1, ConnectedAt = DateTime.UtcNow.AddHours(-2) },
            new ClientSession { Id = 2, ClientId = 1, ConnectedAt = DateTime.UtcNow.AddHours(-1) },
            new ClientSession { Id = 3, ClientId = 1, ConnectedAt = DateTime.UtcNow }
        );
        await db.SaveChangesAsync();

        var controller = new ClientsController(db, ClientDirectory.For(db));
        var result = await controller.GetSessions(1, limit: 2);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var sessions = Assert.IsAssignableFrom<IReadOnlyList<ClientSessionDto>>(okResult.Value);
        Assert.Equal(2, sessions.Count);
        Assert.True(sessions[0].ConnectedAt > sessions[1].ConnectedAt);
    }
}
