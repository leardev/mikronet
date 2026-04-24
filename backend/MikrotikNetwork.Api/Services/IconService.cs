using System.Text.Json;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Loads icon domain mappings (app name → domain, vendor keyword → domain)
/// from app-signatures.json. Used by IconsController for the unified resolve endpoint.
/// </summary>
public sealed class IconService
{
    private Dictionary<string, string> _iconDomains = new(StringComparer.OrdinalIgnoreCase);
    private List<KeyValuePair<string, string>> _vendorDomains = [];

    /// <summary>
    /// Load icon mappings from the JSON signatures file. Call once at startup.
    /// </summary>
    public void LoadMappings(string jsonPath)
    {
        if (!File.Exists(jsonPath))
        {
            Console.WriteLine($"[IconService] Signatures file not found: {jsonPath}");
            return;
        }

        var json = File.ReadAllText(jsonPath);
        using var doc = JsonDocument.Parse(json, new JsonDocumentOptions { CommentHandling = JsonCommentHandling.Skip });
        var root = doc.RootElement;

        if (root.TryGetProperty("iconDomains", out var iconDomains))
        {
            var dict = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (var prop in iconDomains.EnumerateObject())
            {
                if (prop.Name.StartsWith("_")) continue;
                dict[prop.Name] = prop.Value.GetString()!;
            }
            _iconDomains = dict;
        }

        if (root.TryGetProperty("vendorDomains", out var vendorDomains))
        {
            var list = new List<KeyValuePair<string, string>>();
            foreach (var prop in vendorDomains.EnumerateObject())
            {
                if (prop.Name.StartsWith("_")) continue;
                list.Add(new(prop.Name, prop.Value.GetString()!));
            }
            _vendorDomains = list;
        }

        Console.WriteLine($"[IconService] Loaded {_iconDomains.Count} icon domains, {_vendorDomains.Count} vendor domains");
    }

    /// <summary>
    /// Look up a known app/service name → favicon domain (exact match).
    /// </summary>
    public string? GetIconDomain(string name)
    {
        return _iconDomains.TryGetValue(name, out var domain) ? domain : null;
    }

    /// <summary>
    /// Look up a vendor name by keyword substring match → favicon domain.
    /// </summary>
    public string? GetVendorDomain(string vendor)
    {
        var lower = vendor.ToLowerInvariant();
        foreach (var (keyword, domain) in _vendorDomains)
        {
            if (lower.Contains(keyword))
                return domain;
        }
        return null;
    }
}
