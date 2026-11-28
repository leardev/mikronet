using MikrotikNetwork.Api.Services;
using MikrotikNetwork.Api.Services.Polling;

namespace MikrotikNetwork.Tests.Services;

public class RouterOsPollCachingTests
{
    private sealed class ManualClock(DateTimeOffset start) : TimeProvider
    {
        public DateTimeOffset Now { get; set; } = start;
        public override DateTimeOffset GetUtcNow() => Now;
    }

    private static readonly DateTimeOffset Start = new(2026, 11, 28, 12, 0, 0, TimeSpan.Zero);

    private static Func<Task<List<Dictionary<string, string>>>> CountingFetch(Func<int> next) =>
        () => Task.FromResult(new List<Dictionary<string, string>> { new() { ["n"] = next().ToString() } });

    // ── RouterOsReadCache ──

    [Fact]
    public async Task ReadCache_AnswersFromMemoryUntilMaxAgeHasPassed()
    {
        var clock = new ManualClock(Start);
        var cache = new RouterOsReadCache(clock);
        var reads = 0;
        var fetch = CountingFetch(() => ++reads);

        await cache.GetOrFetchAsync("/ip/address/print", RouterOsReadAge.Dynamic, fetch);
        clock.Now = Start + RouterOsReadAge.Dynamic - TimeSpan.FromSeconds(1);
        await cache.GetOrFetchAsync("/ip/address/print", RouterOsReadAge.Dynamic, fetch);
        Assert.Equal(1, reads);

        clock.Now = Start + RouterOsReadAge.Dynamic;
        var rows = await cache.GetOrFetchAsync("/ip/address/print", RouterOsReadAge.Dynamic, fetch);
        Assert.Equal(2, reads);
        Assert.Equal("2", rows[0]["n"]);
    }

    [Fact]
    public async Task ReadCache_KeepsDifferentCommandsApart()
    {
        var cache = new RouterOsReadCache(new ManualClock(Start));
        var reads = 0;
        var fetch = CountingFetch(() => ++reads);

        await cache.GetOrFetchAsync("/interface/print", RouterOsReadAge.Config, fetch);
        await cache.GetOrFetchAsync("/interface/vlan/print", RouterOsReadAge.Config, fetch);

        Assert.Equal(2, reads);
    }

    [Fact]
    public async Task ReadCache_ConnectionAge_NeverExpires()
    {
        var clock = new ManualClock(Start);
        var cache = new RouterOsReadCache(clock);
        var reads = 0;
        var fetch = CountingFetch(() => ++reads);

        await cache.GetOrFetchAsync("/system/routerboard/print", RouterOsReadAge.Connection, fetch);
        clock.Now = Start.AddDays(30);
        await cache.GetOrFetchAsync("/system/routerboard/print", RouterOsReadAge.Connection, fetch);

        Assert.Equal(1, reads);
    }

    [Fact]
    public async Task ReadCache_Clear_ForcesAFreshRead()
    {
        var cache = new RouterOsReadCache(new ManualClock(Start));
        var reads = 0;
        var fetch = CountingFetch(() => ++reads);

        await cache.GetOrFetchAsync("/interface/print", RouterOsReadAge.Config, fetch);
        cache.Clear();
        await cache.GetOrFetchAsync("/interface/print", RouterOsReadAge.Config, fetch);

        Assert.Equal(2, reads);
    }

    [Fact]
    public async Task ReadCache_FailedReadIsNotCached()
    {
        var cache = new RouterOsReadCache(new ManualClock(Start));
        var reads = 0;

        await Assert.ThrowsAsync<IOException>(() => cache.GetOrFetchAsync("/ip/route/print", RouterOsReadAge.Dynamic,
            () => { reads++; throw new IOException("router went away"); }));
        await cache.GetOrFetchAsync("/ip/route/print", RouterOsReadAge.Dynamic, CountingFetch(() => ++reads));

        Assert.Equal(2, reads);
    }

    // ── DnsCacheSchedule ──

    private static readonly Guid Router = Guid.NewGuid();
    private static readonly DateTime T0 = new(2026, 11, 28, 12, 0, 0, DateTimeKind.Utc);

    [Fact]
    public void DnsSchedule_FirstPoll_Dumps()
    {
        var schedule = new DnsCacheSchedule();
        Assert.True(schedule.ShouldDump(Router, T0, [], _ => true));
    }

    [Fact]
    public void DnsSchedule_AllPeersNamed_WaitsForRefreshInterval()
    {
        var schedule = new DnsCacheSchedule();
        schedule.ShouldDump(Router, T0, [], _ => true);

        Assert.False(schedule.ShouldDump(Router, T0.AddSeconds(5), ["1.1.1.1"], _ => true));
        Assert.False(schedule.ShouldDump(Router, T0 + DnsCacheSchedule.RefreshInterval - TimeSpan.FromSeconds(1), ["1.1.1.1"], _ => true));
        Assert.True(schedule.ShouldDump(Router, T0 + DnsCacheSchedule.RefreshInterval, ["1.1.1.1"], _ => true));
    }

    [Fact]
    public void DnsSchedule_NewUnnamedPeer_DumpsImmediately()
    {
        var schedule = new DnsCacheSchedule();
        schedule.ShouldDump(Router, T0, [], _ => true);

        Assert.True(schedule.ShouldDump(Router, T0.AddSeconds(5), ["142.250.185.78"], _ => false));
    }

    [Fact]
    public void DnsSchedule_PeerStillUnnamedAfterDump_DoesNotForceDumpEveryPoll()
    {
        var schedule = new DnsCacheSchedule();
        schedule.ShouldDump(Router, T0, ["203.0.113.9"], _ => false);

        // Direct-IP traffic never gets a DNS name; it must not trigger a dump on each poll
        Assert.False(schedule.ShouldDump(Router, T0.AddSeconds(5), ["203.0.113.9"], _ => false));
        Assert.False(schedule.ShouldDump(Router, T0.AddSeconds(55), ["203.0.113.9"], _ => false));
        // ...but a different new peer still does
        Assert.True(schedule.ShouldDump(Router, T0.AddSeconds(10), ["198.51.100.4"], _ => false));
    }

    [Fact]
    public void DnsSchedule_UnnamedPeerIsRecheckedAfterRecheckWindow()
    {
        var schedule = new DnsCacheSchedule();
        schedule.ShouldDump(Router, T0, ["203.0.113.9"], _ => false);
        // A periodic dump in between doesn't reset the peer's recheck window
        schedule.ShouldDump(Router, T0 + DnsCacheSchedule.RefreshInterval, [], _ => true);

        var afterRecheck = T0 + DnsCacheSchedule.RecheckAfter;
        Assert.True(schedule.ShouldDump(Router, afterRecheck, ["203.0.113.9"], _ => false));
    }

    [Fact]
    public void DnsSchedule_TracksDevicesSeparately()
    {
        var schedule = new DnsCacheSchedule();
        var otherRouter = Guid.NewGuid();
        schedule.ShouldDump(Router, T0, [], _ => true);

        Assert.True(schedule.ShouldDump(otherRouter, T0.AddSeconds(5), [], _ => true));
        Assert.False(schedule.ShouldDump(Router, T0.AddSeconds(5), [], _ => true));
    }

    // ── Destination addresses from conntrack rows ──

    [Fact]
    public void ConnectionDestinationIps_ParsesEveryAddressFormat()
    {
        List<Dictionary<string, string>> rows =
        [
            new() { ["dst-address"] = "142.250.185.78:443" },                      // IPv4 with port
            new() { ["dst-address"] = "1.1.1.1", ["dst-port"] = "53" },             // separate port field
            new() { ["dst-address"] = "[2a00:1450:4001:80b::200e]:443" },           // bracketed IPv6
            new() { ["dst-address"] = "2606:4700::1111", ["dst-port"] = "443" },    // plain IPv6
            new() { ["src-address"] = "10.0.0.5:51000" },                          // no destination
        ];

        Assert.Equal(
            ["142.250.185.78", "1.1.1.1", "2a00:1450:4001:80b::200e", "2606:4700::1111"],
            DevicePollingService.ConnectionDestinationIps(rows));
    }
}
