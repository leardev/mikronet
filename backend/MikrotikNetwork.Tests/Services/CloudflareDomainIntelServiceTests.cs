using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class CloudflareDomainIntelServiceTests
{
    [Fact]
    public void Parse_ReadsRiskTypeVerdict_ApartFromContentCategories()
    {
        // Cloudflare's live answer for its own malware test domain (trimmed); note "risk_type" is singular
        const string json = """
            {
              "result": {
                "domain": "malware.testcategory.com",
                "application": { "id": 1, "name": "Example" },
                "risk_type": [
                  { "id": 117, "super_category_id": 21, "name": "Malware" },
                  { "id": 21, "name": "Security threats" }
                ],
                "content_categories": [
                  { "id": 182, "super_category_id": 34, "name": "CIPA Filter" },
                  { "id": 34, "name": "CIPA" }
                ],
                "type": "Subdomain",
                "popularity_rank": 1000
              },
              "success": true,
              "errors": [],
              "messages": []
            }
            """;

        var result = CloudflareDomainIntelService.Parse("malware.testcategory.com", json);

        Assert.NotNull(result);
        Assert.Equal(["CIPA Filter", "CIPA"], result.Categories.Select(c => c.Name));
        Assert.Equal(["Malware"], result.RiskTypes.Select(c => c.Name)); // the "Security threats" group is dropped
        Assert.Equal("Example", result.Application);
        Assert.Equal(1000, result.PopularityRank);
    }

    [Fact]
    public void Parse_FailedResponse_IsNull() =>
        Assert.Null(CloudflareDomainIntelService.Parse("x.com", """{ "success": false, "errors": [{ "code": 10000 }] }"""));

    [Theory]
    [InlineData("google.com", true)]
    [InlineData("10.3.32.10.in-addr.arpa", false)]
    [InlineData("pve01.appeldorn.loc", true)]
    [InlineData("nas.local", false)]
    [InlineData("printer.lan", false)]
    [InlineData("localhost", false)]
    public void IsLookupable_SkipsNamesCloudflareCannotKnow(string domain, bool expected) =>
        Assert.Equal(expected, CloudflareDomainIntelService.IsLookupable(domain));
}
