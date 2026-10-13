using MikrotikNetwork.Api.Controllers;

namespace MikrotikNetwork.Tests.Controllers;

public class IconsControllerTests
{
    [Theory]
    // Real sites keep the direct favicon.ico attempt
    [InlineData("github.com", true)]
    [InlineData("telekom.de", true)]
    [InlineData("eu.battle.net", true)]
    // Hostnames from this network's traffic that never serve a site of their own
    [InlineData("gw01.appeldorn.loc", false)]
    [InlineData("a.root-servers.net", false)]
    [InlineData("ec2-18-185-31-196.eu-central-1.compute.amazonaws.com", false)]
    [InlineData("172-238-118-237.ip.linodeusercontent.com", false)]
    [InlineData("93.243.107.34.bc.googleusercontent.com", false)]
    [InlineData("lcfrai-in-f188.1e100.net", false)]
    [InlineData("server-13-226-155-100.dus51.r.cloudfront.net", false)]
    [InlineData("mdns.mcast.net", false)]
    [InlineData("unifi01.appeldorn.loc", false)]
    [InlineData("localhost", false)]
    public void MightServeOwnFavicon_SkipsInfrastructureHostnames(string domain, bool expected)
    {
        Assert.Equal(expected, IconsController.MightServeOwnFavicon(domain));
    }
}
