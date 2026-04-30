using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class IconServiceTests
{
    private IconService CreateServiceWithTestData()
    {
        var service = new IconService();
        // Create a temp JSON file with test mappings
        var json = """
        {
            "iconDomains": {
                "HTTPS": "google.com",
                "Steam": "steampowered.com",
                "Discord": "discord.com",
                "Netflix": "netflix.com",
                "YouTube": "youtube.com"
            },
            "vendorDomains": {
                "apple": "apple.com",
                "samsung": "samsung.com",
                "microsoft": "microsoft.com",
                "google": "google.com",
                "ubiquiti": "ui.com"
            }
        }
        """;
        var tmpFile = Path.GetTempFileName();
        File.WriteAllText(tmpFile, json);
        service.LoadMappings(tmpFile);
        File.Delete(tmpFile);
        return service;
    }

    [Fact]
    public void GetIconDomain_KnownApp_ReturnsDomain()
    {
        var service = CreateServiceWithTestData();
        Assert.Equal("steampowered.com", service.GetIconDomain("Steam"));
    }

    [Fact]
    public void GetIconDomain_CaseInsensitive()
    {
        var service = CreateServiceWithTestData();
        Assert.Equal("steampowered.com", service.GetIconDomain("steam"));
        Assert.Equal("steampowered.com", service.GetIconDomain("STEAM"));
    }

    [Fact]
    public void GetIconDomain_UnknownApp_ReturnsNull()
    {
        var service = CreateServiceWithTestData();
        Assert.Null(service.GetIconDomain("UnknownApp"));
    }

    [Fact]
    public void GetVendorDomain_MatchesSubstring()
    {
        var service = CreateServiceWithTestData();
        Assert.Equal("apple.com", service.GetVendorDomain("Apple Inc."));
        Assert.Equal("samsung.com", service.GetVendorDomain("Samsung Electronics"));
    }

    [Fact]
    public void GetVendorDomain_CaseInsensitive()
    {
        var service = CreateServiceWithTestData();
        Assert.Equal("apple.com", service.GetVendorDomain("APPLE"));
        Assert.Equal("microsoft.com", service.GetVendorDomain("MICROSOFT Corporation"));
    }

    [Fact]
    public void GetVendorDomain_NoMatch_ReturnsNull()
    {
        var service = CreateServiceWithTestData();
        Assert.Null(service.GetVendorDomain("Unknown Vendor Corp"));
    }

    [Fact]
    public void LoadMappings_NonexistentFile_DoesNotThrow()
    {
        var service = new IconService();
        service.LoadMappings("/nonexistent/path.json");
        Assert.Null(service.GetIconDomain("anything"));
    }

    [Fact]
    public void GetIconDomain_BeforeLoad_ReturnsNull()
    {
        var service = new IconService();
        Assert.Null(service.GetIconDomain("Steam"));
    }
}
