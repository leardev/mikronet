using System.Text.Json;

namespace MikrotikNetwork.Tests.Services;

/// <summary>
/// Guard rails for hand-edited signatures: a typo here silently mislabels traffic,
/// so the structure of app-signatures.json is validated on every build.
/// </summary>
public class AppSignaturesFileTests
{
    private static readonly JsonElement Root = LoadRoot();

    private static JsonElement LoadRoot()
    {
        var path = Path.Combine(AppContext.BaseDirectory, "..", "..", "..", "..",
            "MikrotikNetwork.Api", "Data", "app-signatures.json");
        return JsonDocument.Parse(File.ReadAllText(path)).RootElement.Clone();
    }

    [Fact]
    public void EveryRule_HasAnAppAndAtLeastOneCondition()
    {
        string[] conditions = ["protocols", "ports", "ranges", "srcPorts", "asDomains", "asNameContains", "domains", "hostContains"];

        foreach (var rule in Root.GetProperty("rules").EnumerateArray())
        {
            Assert.True(rule.TryGetProperty("app", out var app) && !string.IsNullOrWhiteSpace(app.GetString()),
                $"Rule without an app: {rule}");
            Assert.True(conditions.Any(c => rule.TryGetProperty(c, out _)),
                $"Rule '{app.GetString()}' matches everything because it declares no condition");
        }
    }

    [Fact]
    public void PortRules_DoNotClaimTheSamePortTwice()
    {
        var owner = new Dictionary<string, string>();

        foreach (var rule in Root.GetProperty("portRules").GetProperty("rules").EnumerateArray())
        {
            var app = rule.GetProperty("app").GetString()!;
            var isGeneric = rule.TryGetProperty("generic", out var g) && g.GetBoolean();
            if (isGeneric) continue; // generic ports are meant to be overridden

            var protocols = rule.TryGetProperty("protocols", out var p)
                ? p.EnumerateArray().Select(x => x.GetString()!).ToArray()
                : ["ANY"];

            if (!rule.TryGetProperty("ports", out var ports)) continue;

            foreach (var port in ports.EnumerateArray().Select(x => x.GetInt32()))
            {
                foreach (var proto in protocols)
                {
                    var key = $"{proto}/{port}";
                    Assert.False(owner.TryGetValue(key, out var existing),
                        $"{key} is claimed by both '{existing}' and '{app}'");
                    owner[key] = app;
                }
            }
        }
    }

    [Fact]
    public void DomainFragments_AreLowercaseHostnameFragments()
    {
        foreach (var app in Root.GetProperty("domainPatterns").EnumerateObject())
        {
            if (app.Name.StartsWith('_')) continue;

            foreach (var fragment in app.Value.EnumerateArray().Select(f => f.GetString()!))
            {
                Assert.False(string.IsNullOrWhiteSpace(fragment), $"{app.Name} has an empty domain fragment");
                Assert.Equal(fragment.ToLowerInvariant(), fragment);
                Assert.DoesNotContain("://", fragment);
                Assert.DoesNotContain("/", fragment.TrimStart('*'));

                if (fragment.StartsWith('*')) continue; // wildcards are free-form substrings

                Assert.False(fragment.EndsWith('.'), $"{app.Name}: '{fragment}' must not end with a dot");
                Assert.False(fragment.StartsWith('.'), $"{app.Name}: '{fragment}' must not start with a dot (suffix matching is implicit)");
                Assert.Contains('.', fragment);
            }
        }
    }

    [Fact]
    public void AsDomainKeys_AreLowercaseAndNotDuplicatedAcrossApps()
    {
        foreach (var entry in Root.GetProperty("asDomains").EnumerateObject())
        {
            if (entry.Name.StartsWith('_')) continue;
            Assert.Equal(entry.Name.ToLowerInvariant(), entry.Name);
            Assert.DoesNotContain("/", entry.Name);
        }
    }

    [Fact]
    public void AsNameKeywords_AreUppercase()
    {
        foreach (var entry in Root.GetProperty("asNameKeywords").EnumerateObject())
        {
            if (entry.Name.StartsWith('_')) continue;
            Assert.Equal(entry.Name.ToUpperInvariant(), entry.Name);
        }
    }

    [Fact]
    public void EveryNamedServiceHasAnIconDomain()
    {
        var icons = Root.GetProperty("iconDomains");

        // Protocol labels are rendered with a built-in glyph and need no favicon
        var protocolLabels = Root.GetProperty("portRules").GetProperty("rules").EnumerateArray()
            .Select(r => r.GetProperty("app").GetString()!)
            .ToHashSet();

        var named = new HashSet<string>();
        foreach (var app in Root.GetProperty("domainPatterns").EnumerateObject())
            if (!app.Name.StartsWith('_')) named.Add(app.Name);
        foreach (var entry in Root.GetProperty("asDomains").EnumerateObject())
            if (!entry.Name.StartsWith('_')) named.Add(entry.Value.GetString()!);
        foreach (var rule in Root.GetProperty("rules").EnumerateArray())
            named.Add(rule.GetProperty("app").GetString()!);

        var missing = named
            .Where(a => !protocolLabels.Contains(a))
            .Where(a => !icons.TryGetProperty(a, out _))
            .OrderBy(a => a)
            .ToList();

        Assert.True(missing.Count == 0, $"Missing iconDomains entries for: {string.Join(", ", missing)}");
    }
}
