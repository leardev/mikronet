using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class RouterOsDurationTests
{
    [Theory]
    [InlineData("13h41m34s", 49294)]   // idle TCP flow, counting down from tcp-established-timeout
    [InlineData("23h59m58s", 86398)]   // freshly reset established timeout
    [InlineData("1d2h", 93600)]
    [InlineData("9m59s", 599)]
    [InlineData("10s", 10)]
    [InlineData("1w", 604800)]
    [InlineData("0s", 0)]
    [InlineData("30", 30)]             // some builds report bare seconds
    public void Parse_ReturnsSeconds(string value, double expected)
    {
        Assert.Equal(expected, DevicePollingService.ParseRouterOsDuration(value));
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("never")]
    [InlineData("h30m")]
    public void Parse_InvalidOrAbsent_ReturnsNull(string? value)
    {
        Assert.Null(DevicePollingService.ParseRouterOsDuration(value));
    }
}
