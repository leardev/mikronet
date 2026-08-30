using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Seeds the database with realistic demo data for E2E testing.
/// Activated by setting the environment variable SEED_DEMO_DATA=true.
/// </summary>
public static class DemoSeedService
{
    public static void Seed(AppDbContext db)
    {
        // Idempotent — skip if data already exists
        if (db.Devices.Any() || db.Clients.Any())
            return;

        var now = DateTime.UtcNow;

        // ── Devices ──────────────────────────────────────────────
        var router = new Device
        {
            Id = Guid.NewGuid(),
            Name = "Main Router",
            Host = "192.168.1.1",
            Port = 8728,
            Username = "admin",
            EncryptedPassword = "demo",
            DeviceType = DeviceType.RouterOsRouter,
            Status = DeviceStatus.Online,
            Model = "RB4011iGS+",
            FirmwareVersion = "7.16.2",
            MacAddress = "AA:BB:CC:00:11:22",
            SerialNumber = "HFG10ABC1234",
            CpuUsage = 12.5,
            MemoryUsed = 256_000_000,
            MemoryTotal = 1_073_741_824,
            UptimeSeconds = 1_234_567,
            CreatedAt = now.AddDays(-30),
            LastSeenAt = now,
            LanInterfaceList = "LAN",
            WanInterfaceList = "WAN",
        };

        var coreSwitch = new Device
        {
            Id = Guid.NewGuid(),
            Name = "Core Switch",
            Host = "192.168.1.2",
            Port = 8728,
            Username = "admin",
            EncryptedPassword = "demo",
            DeviceType = DeviceType.RouterOsSwitch,
            Status = DeviceStatus.Online,
            Model = "CRS326-24G-2S+",
            FirmwareVersion = "7.16.2",
            MacAddress = "AA:BB:CC:00:33:44",
            SerialNumber = "HFG20DEF5678",
            CpuUsage = 3.2,
            MemoryUsed = 64_000_000,
            MemoryTotal = 268_435_456,
            UptimeSeconds = 2_345_678,
            CreatedAt = now.AddDays(-30),
            LastSeenAt = now,
        };

        var officeSwitch = new Device
        {
            Id = Guid.NewGuid(),
            Name = "Office Switch",
            Host = "192.168.1.3",
            Port = 8728,
            Username = "admin",
            EncryptedPassword = "demo",
            DeviceType = DeviceType.RouterOsSwitch,
            Status = DeviceStatus.Offline,
            Model = "CRS312-4C+8XG",
            FirmwareVersion = "7.15.3",
            MacAddress = "AA:BB:CC:00:55:66",
            CpuUsage = 0,
            MemoryUsed = 0,
            MemoryTotal = 268_435_456,
            UptimeSeconds = 0,
            CreatedAt = now.AddDays(-20),
            LastSeenAt = now.AddMinutes(-45),
        };

        db.Devices.AddRange(router, coreSwitch, officeSwitch);

        // ── WAN Info ─────────────────────────────────────────────
        db.WanInfos.Add(new WanInfo
        {
            Id = Guid.NewGuid(),
            DeviceId = router.Id,
            IpAddress = "203.0.113.42",
            Gateway = "203.0.113.1",
            Ipv6Address = "2001:db8:1234:5678::1",
            Ipv6Gateway = "fe80::1",
            Dns1 = "1.1.1.1",
            Dns2 = "8.8.8.8",
            IspName = "Demo ISP",
            Interface = "ether1",
            UptimeSeconds = 1_234_567,
            UpdatedAt = now,
        });

        // ── Device Metrics (last 2 hours, every 30s) ────────────
        var devices = new[] { router, coreSwitch };
        var rng = new Random(42);
        foreach (var device in devices)
        {
            for (int i = 0; i < 240; i++)
            {
                var ts = now.AddSeconds(-i * 30);
                db.DeviceMetrics.Add(new DeviceMetric
                {
                    DeviceId = device.Id,
                    Timestamp = ts,
                    CpuUsage = rng.NextDouble() * 30,
                    MemoryUsed = (long)(device.MemoryTotal!.Value * (0.2 + rng.NextDouble() * 0.3)),
                    TxBytes = rng.Next(100_000, 5_000_000),
                    RxBytes = rng.Next(500_000, 20_000_000),
                    TxRate = rng.Next(10_000, 500_000),
                    RxRate = rng.Next(50_000, 2_000_000),
                });
            }
        }

        // ── Monitored Hosts ──────────────────────────────────────
        // These may already exist from the InitialCreate migration — use existing or create new
        var google = db.MonitoredHosts.FirstOrDefault(h => h.Host == "8.8.8.8");
        var cloudflare = db.MonitoredHosts.FirstOrDefault(h => h.Host == "1.1.1.1");
        var facebook = db.MonitoredHosts.FirstOrDefault(h => h.Host == "facebook.com");

        if (google == null)
        {
            google = new MonitoredHost { Id = Guid.NewGuid(), Label = "Google DNS", Host = "8.8.8.8", Enabled = true, SortOrder = 0 };
            db.MonitoredHosts.Add(google);
        }
        if (cloudflare == null)
        {
            cloudflare = new MonitoredHost { Id = Guid.NewGuid(), Label = "Cloudflare", Host = "1.1.1.1", Enabled = true, SortOrder = 1 };
            db.MonitoredHosts.Add(cloudflare);
        }
        if (facebook == null)
        {
            facebook = new MonitoredHost { Id = Guid.NewGuid(), Label = "Facebook", Host = "facebook.com", Enabled = true, SortOrder = 2 };
            db.MonitoredHosts.Add(facebook);
        }
        db.SaveChanges();

        // ── Latency Measurements (last 2 hours) ─────────────────
        foreach (var host in new[] { google, cloudflare, facebook })
        {
            var baseLatency = host.Label switch { "Google DNS" => 12.0, "Cloudflare" => 8.0, _ => 25.0 };
            for (int i = 0; i < 240; i++)
            {
                db.LatencyMeasurements.Add(new LatencyMeasurement
                {
                    MonitoredHostId = host.Id,
                    Timestamp = now.AddSeconds(-i * 30),
                    LatencyMs = baseLatency + rng.NextDouble() * 10 - 2,
                    IsTimeout = rng.Next(100) < 2,
                });
            }
        }

        // ── Clients ──────────────────────────────────────────────
        var clientDefs = new (string name, string mac, string ip, string icon, bool wired, string? vendor, string? wifi, int? channel)[]
        {
            ("Gaming PC", "DE:AD:BE:EF:00:01", "192.168.1.100", "desktop", true, "Intel Corporate", null, null),
            ("iPhone 15 Pro", "DE:AD:BE:EF:00:02", "192.168.1.101", "phone", false, "Apple, Inc.", "wifi6", 36),
            ("MacBook Pro", "DE:AD:BE:EF:00:03", "192.168.1.102", "laptop", false, "Apple, Inc.", "wifi6e", 149),
            ("Samsung TV", "DE:AD:BE:EF:00:04", "192.168.1.103", "tv", true, "Samsung Electronics", null, null),
            ("iPad Air", "DE:AD:BE:EF:00:05", "192.168.1.104", "tablet", false, "Apple, Inc.", "wifi6", 6),
            ("Work Laptop", "DE:AD:BE:EF:00:06", "192.168.1.105", "laptop", true, "Dell Inc.", null, null),
            ("Ring Doorbell", "DE:AD:BE:EF:00:07", "192.168.1.106", "camera", false, "Amazon Technologies", "wifi4", 1),
            ("Sonos Speaker", "DE:AD:BE:EF:00:08", "192.168.1.107", "speaker", false, "Sonos, Inc.", "wifi5", 44),
            ("HP Printer", "DE:AD:BE:EF:00:09", "192.168.1.108", "printer", true, "HP Inc.", null, null),
            ("PS5", "DE:AD:BE:EF:00:0A", "192.168.1.109", "console", true, "Sony Interactive Entertainment", null, null),
            ("NAS Server", "DE:AD:BE:EF:00:0B", "192.168.1.110", "server", true, "Synology Incorporated", null, null),
            ("Pixel 8", "DE:AD:BE:EF:00:0C", "192.168.1.111", "phone", false, "Google, Inc.", "wifi6e", 6),
        };

        var clients = new List<Client>();
        foreach (var (name, mac, ip, icon, wired, vendor, wifi, channel) in clientDefs)
        {
            var client = new Client
            {
                MacAddress = mac,
                IpAddress = ip,
                Ipv6Address = wired ? $"fd00::1:{ip.Split('.').Last()}" : null,
                Hostname = name.ToLowerInvariant().Replace(" ", "-"),
                DisplayName = name,
                Icon = icon,
                MacVendor = vendor,
                Source = "Mikrotik",
                Interface = wired ? "ether2" : "wlan1",
                IsWired = wired,
                WifiTechnology = wifi,
                WifiChannel = channel,
                LinkSpeedMbps = wired ? 1000 : (wifi == "wifi6e" ? 2400 : wifi == "wifi6" ? 1200 : wifi == "wifi5" ? 866 : 300),
                Rssi = wired ? null : rng.Next(-75, -30),
                Signal = wired ? null : rng.Next(-70, -25),
                IsConnected = true,
                TxBytes = rng.Next(10_000_000, 500_000_000),
                RxBytes = rng.Next(50_000_000, 2_000_000_000),
                TxRate = rng.Next(1000, 500_000),
                RxRate = rng.Next(5000, 2_000_000),
                FirstSeenAt = now.AddDays(-rng.Next(1, 30)),
                LastSeenAt = now,
            };
            clients.Add(client);
        }
        db.Clients.AddRange(clients);
        db.SaveChanges(); // flush to get Client IDs

        // ── ARP Entries ──────────────────────────────────────────
        // Assign wired clients to their physical switch for realistic topology
        var clientSwitchAssignment = new Dictionary<string, (Guid deviceId, string iface)>
        {
            { "DE:AD:BE:EF:00:01", (coreSwitch.Id, "ether3") },   // Gaming PC
            { "DE:AD:BE:EF:00:04", (coreSwitch.Id, "ether5") },   // Samsung TV
            { "DE:AD:BE:EF:00:06", (officeSwitch.Id, "ether2") }, // Work Laptop
            { "DE:AD:BE:EF:00:09", (coreSwitch.Id, "ether8") },   // HP Printer
            { "DE:AD:BE:EF:00:0A", (coreSwitch.Id, "ether4") },   // PS5
            { "DE:AD:BE:EF:00:0B", (coreSwitch.Id, "ether6") },   // NAS Server
        };

        foreach (var client in clients)
        {
            var (devId, iface) = clientSwitchAssignment.TryGetValue(client.MacAddress, out var assignment)
                ? assignment
                : (router.Id, client.Interface!);

            db.ArpEntries.Add(new ArpEntry
            {
                DeviceId = devId,
                IpAddress = client.IpAddress!,
                MacAddress = client.MacAddress,
                Ipv6Address = client.Ipv6Address,
                Interface = iface,
                Hostname = client.Hostname,
                IsComplete = true,
                LastSeenAt = now,
            });
        }

        // ── Client Sessions (2-4 sessions per client) ────────────
        foreach (var client in clients)
        {
            var sessionCount = rng.Next(2, 5);
            var sessionBase = now.AddDays(-7);
            for (int i = 0; i < sessionCount; i++)
            {
                var connAt = sessionBase.AddHours(rng.Next(0, 168));
                var durHours = rng.Next(1, 48);
                db.ClientSessions.Add(new ClientSession
                {
                    ClientId = client.Id,
                    ConnectedAt = connAt,
                    DisconnectedAt = i < sessionCount - 1 ? connAt.AddHours(durHours) : null,
                    TxBytes = rng.Next(1_000_000, 100_000_000),
                    RxBytes = rng.Next(5_000_000, 500_000_000),
                    IpAddress = client.IpAddress,
                    Interface = client.Interface,
                    Signal = client.IsWired == true ? null : rng.Next(-70, -30),
                    WifiChannel = client.WifiChannel,
                });
            }
        }

        // ── Traffic Entries ──────────────────────────────────────
        var apps = new (string app, string proto, int port, string? domain, string? asn, string? country)[]
        {
            ("HTTPS", "TCP", 443, "www.google.com", "AS15169 Google LLC", "US"),
            ("HTTPS", "TCP", 443, "www.youtube.com", "AS15169 Google LLC", "US"),
            ("HTTPS", "TCP", 443, "www.netflix.com", "AS2906 Netflix Inc", "US"),
            ("DNS", "UDP", 53, null, null, null),
            ("HTTP", "TCP", 80, "example.com", "AS13335 Cloudflare", "US"),
            ("Steam", "TCP", 27015, "steampowered.com", "AS32590 Valve Corporation", "US"),
            ("Discord", "UDP", 50000, "discord.gg", "AS13335 Cloudflare", "US"),
            ("Teamspeak", "UDP", 9987, "ts3.example.com", null, "DE"),
            ("HTTPS", "TCP", 443, "www.twitch.tv", "AS46489 Twitch Interactive", "US"),
            ("HTTPS", "TCP", 443, "github.com", "AS36459 GitHub Inc", "US"),
            ("HTTPS", "TCP", 443, "facebook.com", "AS32934 Facebook Inc", "US"),
            ("Battle.net", "TCP", 1119, "blizzard.com", "AS57976 Blizzard Entertainment", "US"),
            ("HTTPS", "TCP", 443, "reddit.com", "AS54113 Fastly Inc", "US"),
            ("HTTPS", "TCP", 443, "amazon.de", "AS16509 Amazon.com Inc", "DE"),
            ("HTTPS", "TCP", 443, "outlook.office365.com", "AS8075 Microsoft Corporation", "NL"),
        };

        // Generate traffic for last 4 hours
        for (int i = 0; i < 480; i++)
        {
            var ts = now.AddSeconds(-i * 30);
            var appIdx = rng.Next(apps.Length);
            var (app, proto, port, domain, asn, country) = apps[appIdx];
            var clientIdx = rng.Next(clients.Count);

            db.TrafficEntries.Add(new TrafficEntry
            {
                DeviceId = router.Id,
                Timestamp = ts,
                Application = app,
                Protocol = proto,
                Port = port,
                TxBytes = rng.Next(1000, 2_000_000),
                RxBytes = rng.Next(5000, 10_000_000),
                SourceIp = clients[clientIdx].IpAddress,
                DestinationIp = $"{rng.Next(1, 255)}.{rng.Next(0, 255)}.{rng.Next(0, 255)}.{rng.Next(1, 255)}",
                DestinationDomain = domain,
                DestinationAsn = asn,
                DestinationCountry = country,
            });
        }

        // ── Geo Traffic Summaries ────────────────────────────────
        var countries = new (string code, string name)[]
        {
            ("US", "United States"), ("DE", "Germany"), ("NL", "Netherlands"),
            ("GB", "United Kingdom"), ("FR", "France"), ("JP", "Japan"),
            ("AU", "Australia"), ("CA", "Canada"), ("BR", "Brazil"), ("SE", "Sweden"),
        };

        for (int hour = 0; hour < 4; hour++)
        {
            var bucket = now.AddHours(-hour).Date.AddHours(now.AddHours(-hour).Hour);
            foreach (var (code, name) in countries)
            {
                var weight = code == "US" ? 10.0 : code == "DE" ? 5.0 : 1.0;
                db.GeoTrafficSummaries.Add(new GeoTrafficSummary
                {
                    BucketTime = bucket,
                    CountryCode = code,
                    CountryName = name,
                    TxBytes = (long)(rng.Next(100_000, 5_000_000) * weight),
                    RxBytes = (long)(rng.Next(500_000, 20_000_000) * weight),
                    ConnectionCount = (long)(rng.Next(10, 200) * weight),
                });
            }
        }

        // ── Topology Links (LLDP/CDP neighbors) ────────────────
        db.TopologyLinks.AddRange(
            new TopologyLink
            {
                DeviceId = router.Id,
                LocalInterface = "sfp-sfpplus1",
                RemoteDeviceId = coreSwitch.Id,
                RemoteIdentity = "Core Switch",
                RemoteIp = "192.168.1.2",
                RemoteInterface = "sfp-sfpplus1",
                RemotePlatform = "MikroTik",
                LastSeenAt = now,
            },
            new TopologyLink
            {
                DeviceId = coreSwitch.Id,
                LocalInterface = "ether24",
                RemoteDeviceId = officeSwitch.Id,
                RemoteIdentity = "Office Switch",
                RemoteIp = "192.168.1.3",
                RemoteInterface = "ether1",
                RemotePlatform = "MikroTik",
                LastSeenAt = now,
            },
            new TopologyLink
            {
                DeviceId = router.Id,
                LocalInterface = "ether5",
                RemoteDeviceId = null,
                RemoteIdentity = "Living Room AP",
                RemoteIp = "192.168.1.10",
                RemoteInterface = "ether0",
                RemotePlatform = "MikroTik cAP ac",
                LastSeenAt = now,
            },
            new TopologyLink
            {
                DeviceId = coreSwitch.Id,
                LocalInterface = "ether12",
                RemoteDeviceId = null,
                RemoteIdentity = "Office AP",
                RemoteIp = "192.168.1.11",
                RemoteInterface = "ether0",
                RemotePlatform = "MikroTik wAP ac",
                LastSeenAt = now,
            }
        );

        db.SaveChanges();

        Console.WriteLine($"[DemoSeed] Inserted {db.Devices.Count()} devices, {db.Clients.Count()} clients, " +
                          $"{db.TrafficEntries.Count()} traffic entries, {db.GeoTrafficSummaries.Count()} geo summaries");
    }
}
