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
        // No Internet node when there are no routers
        Assert.DoesNotContain(topo.Nodes, n => n.DeviceType == "Internet");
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
        // Router present → Internet gateway node should exist
        Assert.Contains(topo.Nodes, n => n.DeviceType == "Internet");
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
        Assert.False(node.IsDiscovered);
        // Router present → should have Internet gateway node
        Assert.Contains(topo.Nodes, n => n.DeviceType == "Internet");
    }

    [Fact]
    public async Task GetTopology_UnmatchedNeighbor_CreatesSynthesizedNode()
    {
        var db = TestDbContextFactory.Create();
        var routerId = Guid.NewGuid();
        db.Devices.Add(new Device
        {
            Id = routerId, Name = "Router", Host = "10.0.0.1", Port = 8728,
            Username = "admin", EncryptedPassword = "x",
            DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online
        });
        db.TopologyLinks.Add(new TopologyLink
        {
            DeviceId = routerId, LocalInterface = "ether2",
            RemoteDeviceId = null, RemoteIdentity = "MySwitch", RemoteIp = "10.0.0.3",
            RemoteInterface = "ether1", RemotePlatform = "MikroTik CSS326",
            LastSeenAt = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        var controller = new TopologyController(db);
        var result = await controller.GetTopology();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var topo = Assert.IsType<TopologyDto>(okResult.Value);

        var discovered = Assert.Single(topo.Nodes, n => n.IsDiscovered);
        Assert.Equal("MySwitch", discovered.Name);
        Assert.Equal("Switch", discovered.DeviceType);
    }

    [Fact]
    public async Task GetTopology_IncludesConnectedClients()
    {
        var db = TestDbContextFactory.Create();
        var routerId = Guid.NewGuid();
        db.Devices.Add(new Device
        {
            Id = routerId, Name = "Router", Host = "10.0.0.1", Port = 8728,
            Username = "admin", EncryptedPassword = "x",
            DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online
        });
        db.Clients.Add(new Client
        {
            MacAddress = "AA:BB:CC:DD:EE:01",
            IpAddress = "10.0.0.100",
            Hostname = "laptop",
            DisplayName = "My Laptop",
            Icon = "laptop",
            IsConnected = true,
            LastSeenAt = DateTime.UtcNow,
        });
        db.ArpEntries.Add(new ArpEntry
        {
            DeviceId = routerId,
            IpAddress = "10.0.0.100",
            MacAddress = "AA:BB:CC:DD:EE:01",
            Interface = "ether2",
            IsComplete = true,
            LastSeenAt = DateTime.UtcNow,
        });
        await db.SaveChangesAsync();

        var controller = new TopologyController(db);
        var result = await controller.GetTopology();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var topo = Assert.IsType<TopologyDto>(okResult.Value);

        var clientNode = Assert.Single(topo.Nodes, n => n.DeviceType == "Client");
        Assert.Equal("My Laptop", clientNode.Name);
        Assert.Equal("laptop", clientNode.Icon);
        Assert.False(clientNode.IsDiscovered);
        // Link from router to client via ether2
        Assert.Contains(topo.Links, l => l.SourceDeviceId == routerId && l.LocalInterface == "ether2");
    }

    [Fact]
    public async Task GetTopology_ExcludesDisconnectedClients()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.Add(new Client
        {
            MacAddress = "AA:BB:CC:DD:EE:02",
            IpAddress = "10.0.0.101",
            Hostname = "offline-pc",
            Icon = "desktop",
            IsConnected = false,
            LastSeenAt = DateTime.UtcNow.AddHours(-1),
        });
        await db.SaveChangesAsync();

        var controller = new TopologyController(db);
        var result = await controller.GetTopology();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var topo = Assert.IsType<TopologyDto>(okResult.Value);

        Assert.DoesNotContain(topo.Nodes, n => n.DeviceType == "Client");
    }

    [Fact]
    public async Task GetTopology_ClientPrefersSwitch()
    {
        var db = TestDbContextFactory.Create();
        var routerId = Guid.NewGuid();
        var switchId = Guid.NewGuid();
        db.Devices.AddRange(
            new Device { Id = routerId, Name = "Router", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online },
            new Device { Id = switchId, Name = "Switch", Host = "10.0.0.2", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsSwitch, Status = DeviceStatus.Online }
        );
        db.Clients.Add(new Client
        {
            MacAddress = "AA:BB:CC:DD:EE:03",
            IpAddress = "10.0.0.100",
            Icon = "desktop",
            IsConnected = true,
            LastSeenAt = DateTime.UtcNow,
        });
        // ARP on both router and switch
        db.ArpEntries.AddRange(
            new ArpEntry { DeviceId = routerId, IpAddress = "10.0.0.100", MacAddress = "AA:BB:CC:DD:EE:03", Interface = "bridge", IsComplete = true, LastSeenAt = DateTime.UtcNow },
            new ArpEntry { DeviceId = switchId, IpAddress = "10.0.0.100", MacAddress = "AA:BB:CC:DD:EE:03", Interface = "ether5", IsComplete = true, LastSeenAt = DateTime.UtcNow }
        );
        await db.SaveChangesAsync();

        var controller = new TopologyController(db);
        var result = await controller.GetTopology();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var topo = Assert.IsType<TopologyDto>(okResult.Value);

        // Client link should come from the switch, not the router
        var clientLink = Assert.Single(topo.Links, l => l.LocalInterface == "ether5");
        Assert.Equal(switchId, clientLink.SourceDeviceId);
    }

    [Fact]
    public async Task GetTopology_NeighborMatchesKnownNodesByIdentityAndIp_NoDuplicates()
    {
        var db = TestDbContextFactory.Create();
        var gwId = Guid.NewGuid();
        var swId = Guid.NewGuid();
        var configId = Guid.NewGuid();
        db.Devices.AddRange(
            new Device { Id = gwId, Name = "gw01.example.com", Host = "10.8.100.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online },
            new Device { Id = swId, Name = "sw01.example.com", Host = "sw01.example.com", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsSwitch, Status = DeviceStatus.Online }
        );
        db.UnifiConfigs.Add(new UnifiConfig
        {
            Id = configId, ApiHost = "https://10.0.1.1", EncryptedApiKey = "x",
            SiteName = "default", ConnectionStatus = "Connected"
        });
        db.UnifiDevices.Add(new UnifiDevice
        {
            Id = 7, UnifiConfigId = configId, Mac = "AA:BB:CC:DD:EE:07", Name = "First Floor",
            Ip = "10.8.100.11", DeviceType = "uap", Status = "Online"
        });
        db.TopologyLinks.AddRange(
            // Switch seen from the gateway via link-local IPv6 only
            new TopologyLink { DeviceId = gwId, LocalInterface = "sfp-sfpplus1", RemoteIdentity = "sw01.example.com", RemoteIp = "fe80::7a9a:18ff:fed5:719e", RemotePlatform = "MikroTik", LastSeenAt = DateTime.UtcNow },
            // Gateway seen from the switch without an IP
            new TopologyLink { DeviceId = swId, LocalInterface = "sfp-sfpplus1", RemoteIdentity = "gw01.example.com", RemotePlatform = "MikroTik", LastSeenAt = DateTime.UtcNow },
            // UniFi AP advertises its identity without the space
            new TopologyLink { DeviceId = swId, LocalInterface = "ether3", RemoteIdentity = "FirstFloor", RemoteIp = "10.8.100.11", LastSeenAt = DateTime.UtcNow }
        );
        await db.SaveChangesAsync();

        var controller = new TopologyController(db);
        var result = await controller.GetTopology();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var topo = Assert.IsType<TopologyDto>(okResult.Value);

        Assert.DoesNotContain(topo.Nodes, n => n.IsDiscovered);
        var apNodeId = Guid.Parse("00000000-0000-0000-0000-000000000007");
        Assert.Contains(topo.Links, l => l.SourceDeviceId == swId && l.EffectiveTargetId == apNodeId);
        Assert.Contains(topo.Links, l => l.EffectiveTargetId == swId || l.EffectiveTargetId == gwId);
    }
}
