using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class RouterOsVersionTests
{
    [Theory]
    [InlineData("7.22.3", 7, 22, 3, int.MaxValue)]   // stable
    [InlineData("7.23rc2", 7, 23, 0, 2)]              // rc
    [InlineData("7.23beta1", 7, 23, 0, 1)]            // beta
    [InlineData("7.23alpha3", 7, 23, 0, 3)]           // alpha
    [InlineData("7.16", 7, 16, 0, int.MaxValue)]      // no patch
    [InlineData("6.49.10", 6, 49, 10, int.MaxValue)]  // v6
    public void Parse_ExtractsComponents(string version, int major, int minor, int patch, int preRelease)
    {
        var result = RouterOsVersion.Parse(version);
        Assert.NotNull(result);
        Assert.Equal((major, minor, patch, preRelease), result.Value);
    }

    [Fact]
    public void Parse_InvalidVersion_ReturnsNull()
    {
        Assert.Null(RouterOsVersion.Parse("not-a-version"));
        Assert.Null(RouterOsVersion.Parse(""));
    }

    [Theory]
    [InlineData("7.23rc2", "7.22.3", 1)]     // 7.23rc2 > 7.22.3
    [InlineData("7.22.3", "7.22.3", 0)]       // equal
    [InlineData("7.22.3", "7.23rc2", -1)]     // 7.22.3 < 7.23rc2
    [InlineData("7.23", "7.23rc2", 1)]        // stable 7.23 > 7.23rc2
    [InlineData("7.23rc2", "7.23", -1)]       // rc < stable of same version
    [InlineData("7.21.4", "7.22.3", -1)]      // older LTS < newer stable
    [InlineData("7.22.3", "7.21.4", 1)]       // newer stable > older LTS
    public void Compare_OrdersCorrectly(string a, string b, int expectedSign)
    {
        var result = RouterOsVersion.Compare(a, b);
        Assert.Equal(expectedSign, Math.Sign(result));
    }

    [Theory]
    [InlineData("7.23rc2", "7.22.3", "7.21.4", false)]  // rc is ahead of stable → not outdated
    [InlineData("7.22.3", "7.22.3", "7.21.4", false)]    // matches stable → not outdated
    [InlineData("7.21.4", "7.22.3", "7.21.4", false)]    // matches LTS (same branch) → not outdated
    [InlineData("7.20", "7.22.3", "7.21.4", true)]       // older than both, not on LTS branch → outdated
    [InlineData("7.22", "7.22.3", "7.21.4", true)]       // below stable, not on LTS branch → outdated
    [InlineData("7.15.3", "7.22.3", "7.21.4", true)]     // very old, not on LTS branch → outdated
    [InlineData("7.23beta1", "7.22.3", "7.21.4", false)] // beta ahead of stable → not outdated
    // User-reported scenarios: stable is 7.23
    [InlineData("7.23rc2", "7.23", "7.15.3", true)]      // testing track (rc2 < 7.23 stable) → outdated
    [InlineData("7.22.1", "7.23", "7.15.3", true)]       // stable track but behind → outdated
    [InlineData("7.23", "7.23", "7.15.3", false)]        // matches stable → not outdated
    [InlineData("7.15.3", "7.23", "7.15.3", false)]      // matches LTS branch → not outdated
    [InlineData("7.15.2", "7.23", "7.15.3", true)]       // on LTS branch but behind → outdated
    [InlineData("7.24rc1", "7.23", "7.15.3", false)]     // testing ahead of stable → not outdated
    public void IsOutdated_DetectsCorrectly(string installed, string? stable, string? lts, bool expected)
    {
        Assert.Equal(expected, RouterOsVersion.IsOutdated(installed, stable, lts));
    }
}
