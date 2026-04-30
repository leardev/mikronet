using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class DemoSeedServiceTests
{
    [Fact]
    public void Seed_EmptyDatabase_SeedsData()
    {
        var db = TestDbContextFactory.Create();
        // MonitoredHosts are already seeded by EnsureCreated (via HasData)

        DemoSeedService.Seed(db);

        Assert.True(db.Devices.Any());
        Assert.True(db.Clients.Any());
        Assert.True(db.DeviceMetrics.Any());
        Assert.True(db.TrafficEntries.Any());
        Assert.True(db.LatencyMeasurements.Any());
        Assert.True(db.GeoTrafficSummaries.Any());
    }

    [Fact]
    public void Seed_AlreadySeeded_IsIdempotent()
    {
        var db = TestDbContextFactory.Create();

        DemoSeedService.Seed(db);
        var deviceCount = db.Devices.Count();

        DemoSeedService.Seed(db);
        Assert.Equal(deviceCount, db.Devices.Count());
    }

    [Fact]
    public void Seed_Creates3Devices()
    {
        var db = TestDbContextFactory.Create();

        DemoSeedService.Seed(db);
        Assert.Equal(3, db.Devices.Count());
    }

    [Fact]
    public void Seed_Creates12Clients()
    {
        var db = TestDbContextFactory.Create();

        DemoSeedService.Seed(db);
        Assert.Equal(12, db.Clients.Count());
    }

    [Fact]
    public void Seed_CreatesWanInfo()
    {
        var db = TestDbContextFactory.Create();

        DemoSeedService.Seed(db);
        Assert.Single(db.WanInfos);
    }
}
