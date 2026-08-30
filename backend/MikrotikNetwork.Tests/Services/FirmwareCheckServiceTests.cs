using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class FirmwareCheckServiceTests
{
    [Fact]
    public void ParseTitle_SingleChannel()
    {
        var parsed = FirmwareCheckService.ParseTitle("RouterOS 7.21.5 [long-term]");
        Assert.NotNull(parsed);
        Assert.Equal("7.21.5", parsed.Value.Version);
        Assert.Equal(["long-term"], parsed.Value.Channels);
    }

    [Fact]
    public void ParseTitle_MultipleChannels_KeepsOnlyTrackedOnes()
    {
        // The feed started publishing one release across several channels at once.
        var parsed = FirmwareCheckService.ParseTitle("RouterOS 7.24.1 [stable, testing, development]");
        Assert.NotNull(parsed);
        Assert.Equal("7.24.1", parsed.Value.Version);
        Assert.Equal(["stable"], parsed.Value.Channels);
    }

    [Fact]
    public void ParseTitle_UntrackedChannelsOnly_ReturnsNoChannels()
    {
        var parsed = FirmwareCheckService.ParseTitle("RouterOS 7.25beta3 [testing, development]");
        Assert.NotNull(parsed);
        Assert.Empty(parsed.Value.Channels);
    }

    [Theory]
    [InlineData("MikroTik RouterOS Stable and Long-Term releases")]
    [InlineData("RouterOS 7.24.1")]
    [InlineData("")]
    public void ParseTitle_Unparseable_ReturnsNull(string title)
    {
        Assert.Null(FirmwareCheckService.ParseTitle(title));
    }

    [Fact]
    public void Latest_PicksHighestVersionRegardlessOfOrder()
    {
        Assert.Equal("7.24.1", RouterOsVersion.Latest(["7.23.3", "7.24.1", "7.9.2"]));
        Assert.Null(RouterOsVersion.Latest([]));
    }
}
