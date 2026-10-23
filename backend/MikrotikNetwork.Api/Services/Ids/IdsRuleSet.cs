using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using MikrotikNetwork.Api.Models;
using static MikrotikNetwork.Api.Services.Ids.IdsRuleCatalog;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>A rules file that cannot be used; the message starts with the JSON path of the problem.</summary>
public sealed class IdsRuleException(string message) : Exception(message);

/// <summary>
/// Named values from the rules file's "lists" section, referenced as "@name". An array gives its
/// items; a map (object) gives its keys and also answers lookups for the |map:name template format.
/// </summary>
public sealed class IdsRuleLists
{
    private readonly Dictionary<string, IReadOnlyList<string>> _values = new(StringComparer.Ordinal);
    private readonly Dictionary<string, IReadOnlyDictionary<string, string>> _maps = new(StringComparer.Ordinal);

    public IEnumerable<string> Names => _values.Keys;

    public IReadOnlyDictionary<string, string>? Map(string name) => _maps.GetValueOrDefault(name);

    internal static IdsRuleLists Parse(JsonObject? lists)
    {
        var result = new IdsRuleLists();
        if (lists == null) return result;
        foreach (var (name, node) in lists)
        {
            if (name.StartsWith('_')) continue;
            var path = $"lists.{name}";
            if (!Regex.IsMatch(name, "^[A-Za-z][A-Za-z0-9_-]*$")) throw new IdsRuleException($"{path}: list names use letters, digits, '-' and '_'");
            switch (node)
            {
                case JsonArray array:
                    result._values[name] = [.. array.Select((item, i) => Scalar(item, $"{path}[{i}]"))];
                    break;
                case JsonObject map:
                    var dict = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                    foreach (var (key, value) in map) dict[key] = Scalar(value, $"{path}.{key}");
                    result._maps[name] = dict;
                    result._values[name] = [.. dict.Keys];
                    break;
                default:
                    throw new IdsRuleException($"{path}: a list is an array or an object");
            }
        }
        return result;
    }

    /// <summary>A string, number, "@list" reference or an array of those, flattened to strings.</summary>
    public IReadOnlyList<string> Resolve(JsonNode? node, string path)
    {
        switch (node)
        {
            case JsonArray array:
                var items = new List<string>();
                for (var i = 0; i < array.Count; i++) items.AddRange(Resolve(array[i], $"{path}[{i}]"));
                return items;
            case JsonValue value when value.TryGetValue<string>(out var s) && s.StartsWith('@'):
                return _values.TryGetValue(s[1..], out var list)
                    ? list
                    : throw new IdsRuleException($"{path}: unknown list '{s}' (known: {string.Join(", ", _values.Keys.Select(k => "@" + k))})");
            case JsonValue:
                return [Scalar(node, path)];
            default:
                throw new IdsRuleException($"{path}: expected a value, an array or an \"@list\" reference");
        }
    }

    private static string Scalar(JsonNode? node, string path) => node is JsonValue v
        ? v.GetValueKind() switch
        {
            JsonValueKind.String => v.GetValue<string>(),
            JsonValueKind.Number => v.GetValue<double>().ToString(CultureInfo.InvariantCulture),
            _ => throw new IdsRuleException($"{path}: expected a string or a number"),
        }
        : throw new IdsRuleException($"{path}: expected a string or a number");
}

/// <summary>Settings of a built-in detector, validated against what that detector understands.</summary>
public sealed class IdsRuleParams
{
    public static readonly IdsRuleParams Empty = new();

    private readonly Dictionary<string, double> _numbers = new(StringComparer.Ordinal);
    private readonly Dictionary<string, IReadOnlyList<string>> _strings = new(StringComparer.Ordinal);
    private readonly Dictionary<string, IReadOnlySet<string>> _sets = new(StringComparer.Ordinal);

    public double Number(string name, double fallback) => _numbers.TryGetValue(name, out var v) ? v : fallback;
    public int Int(string name, int fallback) => _numbers.TryGetValue(name, out var v) ? (int)Math.Round(v) : fallback;
    public TimeSpan Minutes(string name, double fallback) => TimeSpan.FromMinutes(Number(name, fallback));
    public IReadOnlyList<string> Strings(string name) => _strings.GetValueOrDefault(name) ?? [];
    /// <summary>Case-insensitive set over <see cref="Strings"/>, built once per load.</summary>
    public IReadOnlySet<string> Set(string name) => _sets.GetValueOrDefault(name) ?? EmptySet;

    private static readonly IReadOnlySet<string> EmptySet = new HashSet<string>();

    internal enum Kind { Number, Strings }

    /// <summary>What each detector reads from "params". An unknown name is an error, which catches typos.</summary>
    internal static readonly IReadOnlyDictionary<string, IReadOnlyDictionary<string, Kind>> Schemas =
        new Dictionary<string, IReadOnlyDictionary<string, Kind>>
        {
            [DnsThreat] = new Dictionary<string, Kind> { ["ignoreSuffixes"] = Kind.Strings },
            [DnsCategory] = new Dictionary<string, Kind> { ["critical"] = Kind.Strings, ["warning"] = Kind.Strings, ["scanIntervalMinutes"] = Kind.Number, ["fetchPerScan"] = Kind.Number, ["ignoreSuffixes"] = Kind.Strings },
            [DnsTunnel] = new Dictionary<string, Kind>
            {
                ["windowMinutes"] = Kind.Number, ["uniqueNames"] = Kind.Number, ["avgLength"] = Kind.Number,
                ["minLabelLength"] = Kind.Number, ["allowlist"] = Kind.Strings,
            },
            [Dga] = new Dictionary<string, Kind>
            {
                ["windowMinutes"] = Kind.Number, ["domains"] = Kind.Number, ["minLabelLength"] = Kind.Number,
                ["minEntropy"] = Kind.Number, ["maxVowelRatio"] = Kind.Number, ["minDigitRatio"] = Kind.Number,
            },
            [LoginFailure] = new Dictionary<string, Kind> { ["windowMinutes"] = Kind.Number, ["warningCount"] = Kind.Number, ["criticalCount"] = Kind.Number },
            [RouterLogin] = new Dictionary<string, Kind> { ["ignoreServiceAccountVia"] = Kind.Strings },
            [ConfigChange] = new Dictionary<string, Kind> { ["sensitiveAreas"] = Kind.Strings },
            [FirewallLog] = new Dictionary<string, Kind> { ["windowMinutes"] = Kind.Number, ["scanPorts"] = Kind.Number },
            [AddressList] = new Dictionary<string, Kind> { ["patterns"] = Kind.Strings },
            [ArpConflict] = new Dictionary<string, Kind> { ["memoryMinutes"] = Kind.Number },
            [ArpMultiIp] = new Dictionary<string, Kind> { ["threshold"] = Kind.Number },
            [RouterHardening] = new Dictionary<string, Kind> { ["ignoreChecks"] = Kind.Strings },
        };

    internal static IdsRuleParams Parse(string ruleId, JsonObject? obj, string path, IdsRuleLists lists)
    {
        if (!Schemas.TryGetValue(ruleId, out var schema))
            throw new IdsRuleException($"{path}: there is no built-in detector '{ruleId}' (known: {string.Join(", ", Schemas.Keys)})");
        var result = new IdsRuleParams();
        if (obj == null) return result;
        foreach (var (name, node) in obj)
        {
            if (name.StartsWith('_')) continue;
            var p = $"{path}.params.{name}";
            if (!schema.TryGetValue(name, out var kind))
                throw new IdsRuleException($"{p}: unknown parameter (known: {string.Join(", ", schema.Keys)})");
            if (kind == Kind.Number)
            {
                var value = RuleQuantity.Parse(node, p);
                if (value < 0) throw new IdsRuleException($"{p}: must not be negative");
                result._numbers[name] = value;
            }
            else
            {
                var values = lists.Resolve(node, p);
                result._strings[name] = values;
                result._sets[name] = new HashSet<string>(values, StringComparer.OrdinalIgnoreCase);
            }
        }
        return result;
    }
}

/// <summary>One rule from the rules file: catalog metadata plus either a connection rule or detector settings.</summary>
public sealed class IdsRule
{
    public required string Id { get; init; }
    public required string Title { get; init; }
    public required string Source { get; init; }
    public required string Description { get; init; }
    /// <summary>Severity shown in the catalog; rules that take it from threat intel show Critical.</summary>
    public required IdsSeverity Severity { get; init; }
    public bool Enabled { get; init; } = true;
    public bool Detector { get; init; }
    public IdsRuleParams Params { get; init; } = IdsRuleParams.Empty;
    internal ConnectionRule? Connection { get; init; }
}

/// <summary>
/// The parsed, validated rules file. Immutable: a reload builds a new set and swaps it in, so a
/// poll that is halfway through always sees one consistent version.
/// </summary>
public sealed class IdsRuleSet
{
    public const string ResourceName = "ids-rules.json";

    internal static readonly JsonDocumentOptions ReadOptions = new() { CommentHandling = JsonCommentHandling.Skip, AllowTrailingCommas = true };

    private static readonly Lazy<IdsRuleSet> LazyDefault = new(() => Parse(LoadDefaultJson()));

    /// <summary>The rules built into the backend, without any override file.</summary>
    public static IdsRuleSet Default => LazyDefault.Value;

    private readonly Dictionary<string, IdsRule> _byId;

    public IReadOnlyList<IdsRule> Rules { get; }
    public IdsRuleLists Lists { get; }
    internal IReadOnlyList<ConnectionRule> ConnectionRules { get; }

    private IdsRuleSet(IReadOnlyList<IdsRule> rules, IdsRuleLists lists)
    {
        Rules = rules;
        Lists = lists;
        _byId = rules.ToDictionary(r => r.Id, StringComparer.Ordinal);
        ConnectionRules = [.. rules.Where(r => r.Enabled && r.Connection != null).Select(r => r.Connection!)];
    }

    public IdsRule? Find(string id) => _byId.GetValueOrDefault(id);

    /// <summary>Unknown ids count as enabled: findings from code paths the file does not describe still get through.</summary>
    public bool IsEnabled(string id) => _byId.TryGetValue(id, out var r) ? r.Enabled : true;

    public IdsRuleParams Params(string id) => _byId.GetValueOrDefault(id)?.Params ?? IdsRuleParams.Empty;

    public IdsSeverity SeverityOf(string id, IdsSeverity fallback) => _byId.GetValueOrDefault(id)?.Severity ?? fallback;

    public static JsonObject LoadDefaultJson()
    {
        using var stream = typeof(IdsRuleSet).Assembly.GetManifestResourceStream(ResourceName)
            ?? throw new InvalidOperationException($"Embedded resource {ResourceName} is missing");
        return JsonNode.Parse(stream, documentOptions: ReadOptions) as JsonObject
            ?? throw new InvalidOperationException($"{ResourceName} is not a JSON object");
    }

    public static IdsRuleSet Parse(JsonObject root)
    {
        foreach (var (key, _) in root)
            if (!key.StartsWith('_') && key is not ("lists" or "rules" or "$schema"))
                throw new IdsRuleException($"{key}: unknown top-level key (expected lists, rules)");

        var lists = IdsRuleLists.Parse(root["lists"] as JsonObject
            ?? (root["lists"] == null ? null : throw new IdsRuleException("lists: must be an object")));
        if (root["rules"] is not JsonArray array) throw new IdsRuleException("rules: must be an array");

        var rules = new List<IdsRule>();
        var ids = new HashSet<string>(StringComparer.Ordinal);
        for (var i = 0; i < array.Count; i++)
        {
            if (array[i] is not JsonObject obj) throw new IdsRuleException($"rules[{i}]: must be an object");
            var id = obj["id"] is JsonValue idValue && idValue.TryGetValue<string>(out var s) ? s : null;
            var path = id != null ? $"rules[{i}] ({id})" : $"rules[{i}]";
            if (id == null || !Regex.IsMatch(id, "^[a-z0-9][a-z0-9-]{0,63}$"))
                throw new IdsRuleException($"{path}.id: required, lowercase letters, digits and '-'");
            if (!ids.Add(id)) throw new IdsRuleException($"{path}.id: duplicate rule id");
            rules.Add(ParseRule(id, obj, path, lists));
        }

        foreach (var rule in rules.Where(r => r.Connection != null))
            foreach (var other in rule.Connection!.SuppressedBy)
                if (!ids.Contains(other)) throw new IdsRuleException($"rules ({rule.Id}).suppressedBy: unknown rule '{other}'");

        return new IdsRuleSet(rules, lists);
    }

    private static readonly HashSet<string> CommonKeys = ["id", "title", "source", "description", "severity", "enabled", "detector", "params"];

    private static IdsRule ParseRule(string id, JsonObject obj, string path, IdsRuleLists lists)
    {
        var detector = Bool(obj["detector"], $"{path}.detector") ?? false;
        var severityText = String(obj["severity"], $"{path}.severity") ?? throw new IdsRuleException($"{path}.severity: required");
        var severity = RuleSeverity.Parse(severityText, $"{path}.severity", allowIntel: !detector);

        if (detector)
        {
            foreach (var (key, _) in obj)
                if (!key.StartsWith('_') && !CommonKeys.Contains(key))
                    throw new IdsRuleException($"{path}.{key}: not used by detector rules (they only take {string.Join(", ", CommonKeys)})");
        }
        else if (obj["params"] != null)
        {
            throw new IdsRuleException($"{path}.params: only detector rules take params");
        }

        return new IdsRule
        {
            Id = id,
            Title = String(obj["title"], $"{path}.title") ?? throw new IdsRuleException($"{path}.title: required"),
            Source = String(obj["source"], $"{path}.source") ?? (detector ? "Other" : "Connections"),
            Description = String(obj["description"], $"{path}.description") ?? "",
            Severity = severity.Fixed ?? IdsSeverity.Critical,
            Enabled = Bool(obj["enabled"], $"{path}.enabled") ?? true,
            Detector = detector,
            Params = detector ? IdsRuleParams.Parse(id, obj["params"] as JsonObject, path, lists) : IdsRuleParams.Empty,
            Connection = detector ? null : ConnectionRule.Compile(id, severity, obj, path, lists, CommonKeys),
        };
    }

    internal static string? String(JsonNode? node, string path) => node switch
    {
        null => null,
        JsonValue v when v.TryGetValue<string>(out var s) => s,
        _ => throw new IdsRuleException($"{path}: must be a string"),
    };

    internal static bool? Bool(JsonNode? node, string path) => node switch
    {
        null => null,
        JsonValue v when v.TryGetValue<bool>(out var b) => b,
        _ => throw new IdsRuleException($"{path}: must be true or false"),
    };

    /// <summary>
    /// Applies an override file onto the defaults. Rules are matched by id and patched field by
    /// field (RFC 7386: objects merge, null deletes, anything else replaces); unknown ids are added.
    /// A list replaces the list of the same name, and "name+" appends to it.
    /// </summary>
    public static JsonObject Merge(JsonObject defaults, JsonObject overlay)
    {
        var result = (JsonObject)defaults.DeepClone();
        foreach (var (key, value) in overlay)
        {
            if (key.StartsWith('_') || key == "$schema") continue;
            switch (key)
            {
                case "lists":
                    if (value is not JsonObject overlayLists) throw new IdsRuleException("lists: must be an object");
                    if (result["lists"] is not JsonObject lists) result["lists"] = lists = [];
                    foreach (var (name, items) in overlayLists)
                    {
                        if (!name.EndsWith('+'))
                        {
                            if (items == null) lists.Remove(name);
                            else lists[name] = items.DeepClone();
                            continue;
                        }
                        var target = name[..^1];
                        if (lists[target] is not JsonArray existing || items is not JsonArray extra)
                            throw new IdsRuleException($"lists.{name}: can only append an array to an existing array list '{target}'");
                        foreach (var item in extra) existing.Add(item?.DeepClone());
                    }
                    break;
                case "rules":
                    if (value is not JsonArray overlayRules) throw new IdsRuleException("rules: must be an array");
                    if (result["rules"] is not JsonArray rules) result["rules"] = rules = [];
                    for (var i = 0; i < overlayRules.Count; i++)
                    {
                        if (overlayRules[i] is not JsonObject patch || String(patch["id"], $"rules[{i}].id") is not { } id)
                            throw new IdsRuleException($"rules[{i}]: each override needs an \"id\"");
                        if (rules.OfType<JsonObject>().FirstOrDefault(r => r["id"]?.GetValue<string>() == id) is { } existingRule)
                            MergePatch(existingRule, patch);
                        else
                            rules.Add(patch.DeepClone());
                    }
                    break;
                default:
                    throw new IdsRuleException($"{key}: unknown top-level key (expected lists, rules)");
            }
        }
        return result;
    }

    private static void MergePatch(JsonObject target, JsonObject patch)
    {
        foreach (var (key, value) in patch)
        {
            if (value == null) target.Remove(key);
            else if (value is JsonObject obj && target[key] is JsonObject existing) MergePatch(existing, obj);
            else target[key] = value.DeepClone();
        }
    }
}

/// <summary>"info", "warning", "critical", or "intel" (the worst matching threat-intel feed).</summary>
internal readonly record struct RuleSeverity(IdsSeverity? Fixed)
{
    public bool FromIntel => Fixed == null;

    public static RuleSeverity Parse(string text, string path, bool allowIntel) => text.ToLowerInvariant() switch
    {
        "info" => new(IdsSeverity.Info),
        "warning" => new(IdsSeverity.Warning),
        "critical" => new(IdsSeverity.Critical),
        "intel" when allowIntel => new(null),
        _ => throw new IdsRuleException($"{path}: expected info, warning, critical{(allowIntel ? " or intel" : "")}"),
    };

    public static IdsSeverity ParseFixed(JsonNode? node, string path) =>
        Parse(IdsRuleSet.String(node, path) ?? throw new IdsRuleException($"{path}: required"), path, allowIntel: false).Fixed!.Value;
}

/// <summary>Numbers with optional units: 100MB, 125KB (1024-based), 30s, 15m, 6h, 2d.</summary>
internal static partial class RuleQuantity
{
    [GeneratedRegex(@"^\s*(?<n>[0-9]+(?:\.[0-9]+)?)\s*(?<u>[A-Za-z]*)\s*$")]
    private static partial Regex QuantityRegex();

    public static double Parse(JsonNode? node, string path)
    {
        if (node is JsonValue v && v.GetValueKind() == JsonValueKind.Number) return v.GetValue<double>();
        if (node is JsonValue s && s.TryGetValue<string>(out var text) && QuantityRegex().Match(text) is { Success: true } m)
        {
            var n = double.Parse(m.Groups["n"].Value, CultureInfo.InvariantCulture);
            double? factor = m.Groups["u"].Value.ToLowerInvariant() switch
            {
                "" or "b" => 1,
                "k" or "kb" => 1024,
                "mb" => 1024d * 1024,
                "gb" => 1024d * 1024 * 1024,
                "tb" => 1024d * 1024 * 1024 * 1024,
                "s" => 1,
                "m" or "min" => 60,
                "h" => 3600,
                "d" => 86400,
                _ => null,
            };
            if (factor != null) return n * factor.Value;
        }
        throw new IdsRuleException($"{path}: expected a number, optionally with a unit (B, KB, MB, GB, TB, s, m, h, d)");
    }
}
