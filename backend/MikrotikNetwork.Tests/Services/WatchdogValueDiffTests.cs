using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class WatchdogValueDiffTests
{
    [Fact]
    public void ParseDns_SplitsFamiliesAndAddresses()
    {
        var records = WatchdogValueDiff.ParseDns("A: 1.2.3.4, 5.6.7.8 | AAAA: 2a00:6020:4ea7:2900::1");

        Assert.Equal(3, records.Count);
        Assert.Equal(new WatchdogValueDiff.DnsRecord("A", "1.2.3.4"), records[0]);
        Assert.Equal(new WatchdogValueDiff.DnsRecord("A", "5.6.7.8"), records[1]);
        Assert.Equal(new WatchdogValueDiff.DnsRecord("AAAA", "2a00:6020:4ea7:2900::1"), records[2]);
    }

    [Fact]
    public void ParseDns_NullOrEmpty_ReturnsNoRecords()
    {
        Assert.Empty(WatchdogValueDiff.ParseDns(null));
        Assert.Empty(WatchdogValueDiff.ParseDns("  "));
    }

    [Fact]
    public void Render_MarksOnlyChangedRecords()
    {
        var diff = WatchdogValueDiff.Render(
            WatchdogCheckType.Dns,
            "A: 94.31.109.130 | AAAA: 2a00:6020:4ea7:2900::1",
            "A: 94.31.109.130");

        var lines = diff.Split('\n');
        Assert.Equal(2, lines.Length);
        Assert.Equal("- AAAA  2a00:6020:4ea7:2900::1", lines[0]);
        Assert.Equal("  A     94.31.109.130", lines[1]);
    }

    [Fact]
    public void Render_AddedRecordIsPrefixedWithPlus()
    {
        var diff = WatchdogValueDiff.Render(WatchdogCheckType.Dns, "A: 1.2.3.4", "A: 1.2.3.4, 5.6.7.8");

        var lines = diff.Split('\n');
        Assert.Equal("+ A  5.6.7.8", lines[0]);
        Assert.Equal("  A  1.2.3.4", lines[1]);
    }

    [Fact]
    public void Render_NonDnsValues_FallsBackToPlainBeforeAfter()
    {
        var diff = WatchdogValueDiff.Render(WatchdogCheckType.Ping, "12.3 ms", "45.6 ms");
        Assert.Equal("- 12.3 ms\n+ 45.6 ms", diff);
    }

    [Fact]
    public void Render_MissingPreviousValue_ShowsOnlyCurrent()
    {
        var diff = WatchdogValueDiff.Render(WatchdogCheckType.Dns, null, "A: 1.2.3.4");
        Assert.Equal("+ A  1.2.3.4", diff);
    }

    [Theory]
    [InlineData(AlertEventType.WatchdogDnsChanged, "Watchdog DNS Changed")]
    [InlineData(AlertEventType.HighCpu, "High CPU")]
    [InlineData(AlertEventType.DeviceOffline, "Device Offline")]
    public void Humanize_SplitsEnumNames(AlertEventType eventType, string expected)
    {
        Assert.Equal(expected, AlertService.Humanize(eventType));
    }
}
