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

    [Fact]
    public async Task GetTopology_NeighborInOtherDomain_DoesNotMatchSameHostLabel()
    {
        var db = TestDbContextFactory.Create();
        var gwId = Guid.NewGuid();
        db.Devices.Add(new Device { Id = gwId, Name = "gw01.example.com", Host = "10.8.100.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online });
        db.TopologyLinks.Add(new TopologyLink { DeviceId = gwId, LocalInterface = "wg-aap", RemoteIdentity = "gw01.appeldorn.example", RemoteIp = "10.5.250.25", RemotePlatform = "MikroTik", LastSeenAt = DateTime.UtcNow });
        await db.SaveChangesAsync();

        var topo = Assert.IsType<TopologyDto>(Assert.IsType<OkObjectResult>((await new TopologyController(db).GetTopology()).Result).Value);

        var peer = Assert.Single(topo.Nodes, n => n.IsDiscovered);
        Assert.Equal("gw01.appeldorn.example", peer.Name);
        Assert.Equal("Router", peer.DeviceType);
        Assert.True(Assert.Single(topo.Links).IsVpn);
    }

    /// <summary>
    /// gw01 ⇄(bond)⇄ sw01 → AP; a hypervisor on a gateway port; a PC on a switch port; a wireless client
    /// behind the AP. Every bridge on the path learns each MAC, so only the edge port may win.
    /// </summary>
    [Fact]
    public async Task GetTopology_PlacesClientsOnTheirBridgeEdgePortWithVlan()
    {
        var db = TestDbContextFactory.Create();
        var gwId = Guid.NewGuid();
        var swId = Guid.NewGuid();
        var configId = Guid.NewGuid();
        db.Devices.AddRange(
            new Device { Id = gwId, Name = "gw01", Host = "10.8.100.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online, MacAddress = "D0:EA:11:C5:BD:7B" },
            new Device { Id = swId, Name = "sw01", Host = "10.8.100.10", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsSwitch, Status = DeviceStatus.Online, MacAddress = "78:9A:18:D5:71:9E" });
        db.UnifiConfigs.Add(new UnifiConfig { Id = configId, ApiHost = "https://10.0.1.1", EncryptedApiKey = "x", SiteName = "default", ConnectionStatus = "Connected" });
        db.UnifiDevices.Add(new UnifiDevice { Id = 7, UnifiConfigId = configId, Mac = "A8:9C:6C:D0:57:3C", Name = "First Floor", Ip = "10.8.100.11", DeviceType = "uap", Status = "Online" });
        db.TopologyLinks.AddRange(
            new TopologyLink { DeviceId = gwId, LocalInterface = "bonding-sw01", RemoteDeviceId = swId, RemoteIdentity = "sw01", RemoteInterface = "bonding-gw01", LastSeenAt = DateTime.UtcNow },
            new TopologyLink { DeviceId = swId, LocalInterface = "bonding-gw01", RemoteDeviceId = gwId, RemoteIdentity = "gw01", RemoteInterface = "bonding-sw01", LastSeenAt = DateTime.UtcNow },
            new TopologyLink { DeviceId = swId, LocalInterface = "ether3-ap01", RemoteIdentity = "FirstFloor", RemoteIp = "10.8.100.11", RemoteInterface = "eth0", LastSeenAt = DateTime.UtcNow });

        const string vm = "BC:24:11:11:ED:F8", pc = "C8:4B:D6:CF:D1:49", phone = "1E:C1:0C:33:2A:37";
        db.BridgeHostEntries.AddRange(
            new BridgeHostEntry { DeviceId = gwId, MacAddress = vm, Interface = "sfp-sfpplus10-pve01", VlanId = 10 },
            new BridgeHostEntry { DeviceId = swId, MacAddress = vm, Interface = "bonding-gw01", VlanId = 10 },
            new BridgeHostEntry { DeviceId = swId, MacAddress = pc, Interface = "ether1-dock", VlanId = 100 },
            new BridgeHostEntry { DeviceId = gwId, MacAddress = pc, Interface = "bonding-sw01", VlanId = 100 },
            new BridgeHostEntry { DeviceId = swId, MacAddress = phone, Interface = "ether3-ap01", VlanId = 110 },
            new BridgeHostEntry { DeviceId = gwId, MacAddress = phone, Interface = "bonding-sw01", VlanId = 110 });
        // Switch ARP rows borrowed from the router used to pull hypervisor VMs under the switch
        db.ArpEntries.Add(new ArpEntry { DeviceId = swId, IpAddress = "10.8.10.46", MacAddress = vm, Interface = "bonding-gw01", IsComplete = true, LastSeenAt = DateTime.UtcNow });
        db.DeviceVlans.AddRange(
            new DeviceVlan { DeviceId = gwId, VlanId = 10, Name = "vlan10-kubernetes", TaggedPorts = "bonding-sw01,sfp-sfpplus10-pve01" },
            new DeviceVlan { DeviceId = gwId, VlanId = 100, Name = "vlan100-management", TaggedPorts = "bonding-sw01" },
            new DeviceVlan { DeviceId = swId, VlanId = 100, TaggedPorts = "bonding-gw01", UntaggedPorts = "ether1-dock" });
        foreach (var (mac, ip) in new[] { (vm, "10.8.10.46"), (pc, "10.8.100.42"), (phone, "10.8.110.243") })
            db.Clients.Add(new Client { MacAddress = mac, IpAddress = ip, Icon = "desktop", IsConnected = true, LastSeenAt = DateTime.UtcNow });
        await db.SaveChangesAsync();

        var topo = Assert.IsType<TopologyDto>(Assert.IsType<OkObjectResult>((await new TopologyController(db).GetTopology()).Result).Value);

        TopologyLinkDto ClientLink(string mac)
        {
            var node = Assert.Single(topo.Nodes, n => n.Name == mac);
            return Assert.Single(topo.Links, l => l.EffectiveTargetId == node.Id);
        }

        // Proxmox MAC prefix → a hypervisor node (named after the port) sits between gw01 and the VM
        var pve = Assert.Single(topo.Nodes, n => n.DeviceType == "Hypervisor");
        Assert.Equal(pve.Id, ClientLink(vm).SourceDeviceId);
        var pveLink = Assert.Single(topo.Links, l => l.EffectiveTargetId == pve.Id);
        Assert.Equal(gwId, pveLink.SourceDeviceId);
        Assert.Equal("sfp-sfpplus10-pve01", pveLink.LocalInterface);
        Assert.Equal([10], pveLink.TaggedVlans!);
        Assert.Equal(10, topo.Nodes.Single(n => n.Name == vm).VlanId);

        var pcLink = ClientLink(pc);
        Assert.Equal(swId, pcLink.SourceDeviceId);
        Assert.Equal("ether1-dock", pcLink.LocalInterface);
        Assert.Equal([100], pcLink.UntaggedVlans!);

        var apNodeId = Guid.Parse("00000000-0000-0000-0000-000000000007");
        Assert.Equal(apNodeId, ClientLink(phone).SourceDeviceId);
        Assert.Equal(110, topo.Nodes.Single(n => n.Name == phone).VlanId);

        var trunk = Assert.Single(topo.Links, l => l.SourceDeviceId == gwId && l.EffectiveTargetId == swId);
        Assert.Equal([10, 100], trunk.TaggedVlans!);
        Assert.Contains(topo.Vlans, v => v is { Id: 10, Name: "vlan10-kubernetes" });
    }

    [Fact]
    public async Task GetTopology_VmMacsOnAPort_HangUnderHypervisorHost()
    {
        var db = TestDbContextFactory.Create();
        var gwId = Guid.NewGuid();
        db.Devices.Add(new Device { Id = gwId, Name = "gw01", Host = "10.8.100.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online });

        // pve01: Mellanox host NIC, a Proxmox-OUI VM and a VM with a hand-assigned MAC
        const string host = "00:02:C9:A6:09:B0", vm = "BC:24:11:40:73:DF", customVm = "02:A0:64:F2:D3:00";
        // A port with only VMware VMs (host itself has no IP) and a plain workstation port
        const string esxVm = "00:50:56:01:02:03", pc = "C8:4B:D6:CF:D1:49";
        foreach (var (mac, port, vlan) in new[]
        {
            (host, "sfp-sfpplus10-pve01", 100), (vm, "sfp-sfpplus10-pve01", 119), (customVm, "sfp-sfpplus10-pve01", 151),
            (esxVm, "ether5-esx01", 10), (pc, "ether1-dock", 100),
        })
        {
            db.BridgeHostEntries.Add(new BridgeHostEntry { DeviceId = gwId, MacAddress = mac, Interface = port, VlanId = vlan });
            db.Clients.Add(new Client { MacAddress = mac, IpAddress = "10.0.0.1", Icon = "desktop", IsConnected = true, LastSeenAt = DateTime.UtcNow });
        }
        await db.SaveChangesAsync();

        var topo = Assert.IsType<TopologyDto>(Assert.IsType<OkObjectResult>((await new TopologyController(db).GetTopology()).Result).Value);
        Guid IdOf(string name) => Assert.Single(topo.Nodes, n => n.Name == name).Id;
        TopologyLinkDto LinkTo(Guid id) => Assert.Single(topo.Links, l => l.EffectiveTargetId == id);

        var pve = Assert.Single(topo.Nodes, n => n.Name == "pve01");
        Assert.Equal("Hypervisor", pve.DeviceType);
        Assert.Equal("sfp-sfpplus10-pve01", LinkTo(pve.Id).LocalInterface);
        Assert.Equal(pve.Id, LinkTo(IdOf(vm)).SourceDeviceId);
        Assert.Equal(pve.Id, LinkTo(IdOf(customVm)).SourceDeviceId);

        var esx = Assert.Single(topo.Nodes, n => n.Name == "esx01");
        Assert.Equal("Hypervisor", esx.DeviceType);
        Assert.Equal(gwId, LinkTo(esx.Id).SourceDeviceId);
        Assert.Equal(esx.Id, LinkTo(IdOf(esxVm)).SourceDeviceId);

        Assert.Equal(gwId, LinkTo(IdOf(pc)).SourceDeviceId);
        Assert.Equal("Client", topo.Nodes.Single(n => n.Name == pc).DeviceType);
    }
}
