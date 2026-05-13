using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class TopologyControllerTests
{
    [Fact]
    public async Task GetTopology_Empty_ReturnsEmptyNodesAndLinks()
    {
        var db = TestDbContextFactory.Create();
        var controller = new TopologyController(db);
        var result = await controller.GetTopology();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var topo = Assert.IsType<TopologyDto>(okResult.Value);
        Assert.Empty(topo.Links);
    }

    [Fact]
    public async Task GetTopology_WithDevices_ReturnsNodes()
    {
        var db = TestDbContextFactory.Create();
        var id1 = Guid.NewGuid();
        var id2 = Guid.NewGuid();
        db.Devices.AddRange(
            new Device { Id = id1, Name = "Router", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online, Model = "RB4011" },
            new Device { Id = id2, Name = "Switch", Host = "10.0.0.2", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsSwitch, Status = DeviceStatus.Offline, Model = "CRS328" }
        );
        await db.SaveChangesAsync();

        var controller = new TopologyController(db);
        var result = await controller.GetTopology();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var topo = Assert.IsType<TopologyDto>(okResult.Value);

        // Should contain at least the 2 Mikrotik devices (plus any seeded ones)
        Assert.Contains(topo.Nodes, n => n.Name == "Router");
        Assert.Contains(topo.Nodes, n => n.Name == "Switch");
        Assert.Contains(topo.Nodes, n => n.Model == "RB4011");
    }

    [Fact]
    public async Task GetTopology_WithLinks_ReturnsLinks()
    {
        var db = TestDbContextFactory.Create();
        var id1 = Guid.NewGuid();
        var id2 = Guid.NewGuid();
        db.Devices.AddRange(
            new Device { Id = id1, Name = "Router", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online },
            new Device { Id = id2, Name = "Switch", Host = "10.0.0.2", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsSwitch, Status = DeviceStatus.Online }
        );
        db.TopologyLinks.Add(new TopologyLink
        {
            DeviceId = id1, LocalInterface = "ether1",
            RemoteDeviceId = id2, RemoteIdentity = "Switch", RemoteIp = "10.0.0.2",
            RemoteInterface = "ether1", RemotePlatform = "MikroTik",
            LastSeenAt = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        var controller = new TopologyController(db);
        var result = await controller.GetTopology();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var topo = Assert.IsType<TopologyDto>(okResult.Value);

        Assert.Contains(topo.Links, l => l.SourceDeviceId == id1 && l.TargetDeviceId == id2);
    }

    [Fact]
    public async Task GetTopology_IncludesUnifiDevices()
    {
        var db = TestDbContextFactory.Create();
        var configId = Guid.NewGuid();
        db.UnifiConfigs.Add(new UnifiConfig
        {
            Id = configId, ApiHost = "https://10.0.1.1", EncryptedApiKey = "x",
            SiteName = "default", ConnectionStatus = "Connected"
        });
        db.UnifiDevices.Add(new UnifiDevice
        {
            Id = 42, UnifiConfigId = configId, Mac = "AA:BB:CC:DD:EE:FF", Name = "UniFi AP",
            Ip = "10.0.1.100", DeviceType = "UAP", Status = "Online", Model = "U6-Pro"
        });
        await db.SaveChangesAsync();

        var controller = new TopologyController(db);
        var result = await controller.GetTopology();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var topo = Assert.IsType<TopologyDto>(okResult.Value);

        Assert.Contains(topo.Nodes, n => n.Name == "UniFi AP");
    }

    [Fact]
    public async Task GetTopology_NodeContainsStatusAndType()
    {
        var db = TestDbContextFactory.Create();
        var id = Guid.NewGuid();
        db.Devices.Add(new Device
        {
            Id = id, Name = "GW", Host = "10.0.0.1", Port = 8728,
            Username = "admin", EncryptedPassword = "x",
            DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online
        });
        await db.SaveChangesAsync();

        var controller = new TopologyController(db);
        var result = await controller.GetTopology();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var topo = Assert.IsType<TopologyDto>(okResult.Value);

        var node = Assert.Single(topo.Nodes, n => n.Id == id);
        Assert.Equal("Online", node.Status);
        Assert.Equal("RouterOsRouter", node.DeviceType);
    }
}
