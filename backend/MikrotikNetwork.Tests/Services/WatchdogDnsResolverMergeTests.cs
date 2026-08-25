using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class WatchdogDnsResolverMergeTests
{
    private static WatchdogDnsResolver.DnsFamilyResult Answered(params string[] addresses) =>
        new([.. addresses], true, null);

    private static WatchdogDnsResolver.DnsFamilyResult Lost(string error = "timeout") =>
        new([], false, error);

    [Fact]
    public void Merge_BothAnswered_RendersCanonicalValue()
    {
        var outcome = WatchdogDnsResolver.Merge(null, Answered("94.31.109.130"), Answered("2a00:6020:4ea7:2900::1"));

        Assert.True(outcome.Success);
        Assert.Equal("A: 94.31.109.130 | AAAA: 2a00:6020:4ea7:2900::1", outcome.Value);
    }

    [Fact]
    public void Merge_LostAaaaLookup_KeepsPreviousAaaaRecords()
    {
        var previous = "A: 94.31.109.130 | AAAA: 2a00:6020:4ea7:2900::1";

        var outcome = WatchdogDnsResolver.Merge(previous, Answered("94.31.109.130"), Lost());

        Assert.True(outcome.Success);
        Assert.Equal(previous, outcome.Value);
    }

    [Fact]
    public void Merge_LostALookup_KeepsPreviousARecords()
    {
        var previous = "A: 94.31.109.130 | AAAA: 2a00:6020:4ea7:2900::1";

        var outcome = WatchdogDnsResolver.Merge(previous, Lost(), Answered("2a00:6020:4ea7:2900::1"));

        Assert.True(outcome.Success);
        Assert.Equal(previous, outcome.Value);
    }

    [Fact]
    public void Merge_AaaaAnsweredEmpty_DropsTheRecord()
    {
        var outcome = WatchdogDnsResolver.Merge(
            "A: 94.31.109.130 | AAAA: 2a00:6020:4ea7:2900::1",
            Answered("94.31.109.130"),
            Answered());

        Assert.True(outcome.Success);
        Assert.Equal("A: 94.31.109.130", outcome.Value);
    }

    [Fact]
    public void Merge_BothLookupsLost_Fails()
    {
        var outcome = WatchdogDnsResolver.Merge("A: 94.31.109.130", Lost("SERVFAIL"), Lost());

        Assert.False(outcome.Success);
        Assert.Equal("SERVFAIL", outcome.Error);
    }

    [Fact]
    public void Merge_BothAnsweredEmpty_Fails()
    {
        var outcome = WatchdogDnsResolver.Merge(null, Answered(), Answered());

        Assert.False(outcome.Success);
        Assert.Equal("No A or AAAA records", outcome.Error);
    }

    [Fact]
    public void Merge_LostLookupWithoutBaseline_DoesNotInventRecords()
    {
        var outcome = WatchdogDnsResolver.Merge(null, Answered(), Lost("timeout"));

        Assert.False(outcome.Success);
        Assert.Equal("timeout", outcome.Error);
    }
}
