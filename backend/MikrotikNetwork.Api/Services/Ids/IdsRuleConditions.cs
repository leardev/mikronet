using System.Net;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using MikrotikNetwork.Api.Dtos;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>One open flow as the connection rules see it, with the per-poll facts computed once.</summary>
internal sealed class FlowFacts(ActiveConnectionDto conn, string clientKey, string label, double? ageSeconds,
    Func<ActiveConnectionDto, IReadOnlyList<ThreatMatch>> intelOf)
{
    public ActiveConnectionDto Conn { get; } = conn;
    public string ClientKey { get; } = clientKey;
    public string Label { get; } = label;
    public double? AgeSeconds { get; } = ageSeconds;

    private bool? _publicPeer;
    public bool PublicPeer => _publicPeer ??= NetworkHelpers.IsPublicIp(Conn.PeerIp);

    private IReadOnlyList<ThreatMatch>? _intel;
    /// <summary>Feed matches for the peer; empty for LAN peers, which no feed lists.</summary>
    public IReadOnlyList<ThreatMatch> Intel => _intel ??= PublicPeer ? intelOf(Conn) : [];

    public bool IsTcp => string.Equals(Conn.Protocol, "TCP", StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// Numeric fields shared by conditions, aggregates and templates. Rules resolve a name to its
    /// accessor once when the file loads, so evaluating a flow never looks a field up by name.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, Func<FlowFacts, double?>> NumberFields = new Dictionary<string, Func<FlowFacts, double?>>
    {
        ["port"] = f => f.Conn.Port,
        ["txBytes"] = f => f.Conn.TxBytes,
        ["rxBytes"] = f => f.Conn.RxBytes,
        ["totalBytes"] = f => f.Conn.TotalBytes,
        ["rate"] = f => f.Conn.RxRate + f.Conn.TxRate,
        ["connections"] = f => f.Conn.ConnectionCount,
        ["age"] = f => f.AgeSeconds,
        ["ageHours"] = f => f.AgeSeconds / 3600,
        ["uploadRatio"] = f => (double)f.Conn.TxBytes / Math.Max(f.Conn.RxBytes, 1),
    };

    /// <summary>Text fields for groupBy and countDistinct.</summary>
    public static readonly IReadOnlyDictionary<string, Func<FlowFacts, string?>> TextFields = new Dictionary<string, Func<FlowFacts, string?>>
    {
        ["client"] = f => f.ClientKey,
        ["peer"] = f => f.Conn.PeerIp,
        ["port"] = f => f.Conn.Port?.ToString(),
        ["domain"] = f => f.Conn.Domain,
        ["host"] = f => f.Conn.Domain ?? f.Conn.PeerIp,
        ["protocol"] = f => f.Conn.Protocol,
        ["direction"] = f => f.Conn.IsInbound ? "inbound" : "outbound",
        ["application"] = f => f.Conn.Application,
        ["flow"] = f => f.Conn.Id,
    };
}

/// <summary>Which threat-intel categories a rule cares about; globs like "tor-*" work.</summary>
internal sealed record IntelFilter(IReadOnlyList<string> Include, IReadOnlyList<string> Exclude)
{
    public bool Accepts(ThreatMatch m) =>
        (Include.Count == 0 || Include.Any(p => AddressListRules.MatchesPattern(m.Category, p)))
        && !Exclude.Any(p => AddressListRules.MatchesPattern(m.Category, p));

    public IEnumerable<ThreatMatch> Apply(IReadOnlyList<ThreatMatch> matches) => matches.Where(Accepts);
}

/// <summary>
/// A compiled condition. Cost orders the parts of an AND so cheap field checks run before list
/// lookups and threat-intel matching.
/// </summary>
internal sealed record FlowCondition(Func<FlowFacts, bool> Test, int Cost, IntelFilter? Intel = null)
{
    public static readonly FlowCondition True = new(_ => true, 0);

    /// <summary>The condition as written, e.g. "port @riskyPorts".</summary>
    public string Describe { get; init; } = "";

    /// <summary>
    /// Why a flow that passes <see cref="Test"/> matched, one line per leaf condition with the
    /// flow's actual value ("port 445 ∈ @riskyPorts"). Only called for flows that fired a rule.
    /// </summary>
    public Func<FlowFacts, IEnumerable<string>> Explain { get; init; } = _ => [];

    public static FlowCondition Compile(JsonNode? node, string path, IdsRuleLists lists)
    {
        if (node is not JsonObject obj) throw new IdsRuleException($"{path}: a condition is an object of field matchers");
        var parts = new List<FlowCondition>();
        foreach (var (key, value) in obj)
        {
            if (key.StartsWith('_')) continue;
            var p = $"{path}.{key}";
            var condition = key switch
            {
                "all" => And(Items(value, p).Select((n, i) => Compile(n, $"{p}[{i}]", lists))),
                "any" => Or(Items(value, p).Select((n, i) => Compile(n, $"{p}[{i}]", lists))),
                "not" => Not(Compile(value, p, lists)),
                "direction" => Direction(value, p),
                "protocol" => TextSet(lists.Resolve(value, p), f => f.Conn.Protocol),
                "port" => Port(value, p, lists),
                "peer" => PeerScope(value, p),
                "peerIp" => Ip(lists.Resolve(value, p), p, f => f.Conn.PeerIp),
                "clientIp" => Ip(lists.Resolve(value, p), p, f => f.Conn.ClientIp),
                "client" => Client(lists.Resolve(value, p), p),
                "domain" => Domain(value, p, lists),
                "application" => TextSet(lists.Resolve(value, p), f => f.Conn.Application),
                "unclassified" => Flag(value, p, f => ConnectionRules.IsUnclassified(f.Conn.Application)),
                "tcpState" => TextSet(lists.Resolve(value, p), f => f.Conn.TcpState),
                "txBytes" or "rxBytes" or "totalBytes" or "rate" or "connections" or "age" or "uploadRatio" =>
                    new FlowCondition(NumberTest.Parse(value, p).For(FlowFacts.NumberFields[key]), 1),
                "intel" => IntelMatch(value, p, lists),
                _ => throw new IdsRuleException($"{p}: unknown condition (known: all, any, not, direction, protocol, port, peer, peerIp, clientIp, client, domain, application, unclassified, tcpState, txBytes, rxBytes, totalBytes, rate, connections, age, uploadRatio, intel)"),
            };
            parts.Add(key is "all" or "any" or "not" ? condition : Leaf(condition, key, value));
        }
        return And(parts);
    }

    // ── Explanations ──

    private static FlowCondition Leaf(FlowCondition condition, string key, JsonNode? value)
    {
        var requirement = Requirement(value);
        var isSet = value is JsonArray || (value is JsonValue v && v.TryGetValue<string>(out var s) && s.StartsWith('@'));
        return condition with
        {
            Describe = $"{key} {requirement}",
            Explain = f =>
            {
                var actual = Actual(key, f, condition.Intel);
                if (requirement == "exists false") return [$"no {key}"];
                return [requirement.Length > 0 && "≥>≤<=".Contains(requirement[0]) ? $"{key} {actual} {requirement}"
                    : isSet ? $"{key} {actual} ∈ {requirement}"
                    : string.Equals(actual, requirement, StringComparison.OrdinalIgnoreCase) ? $"{key} {actual}"
                    : $"{key} {actual} ({requirement})"];
            },
        };
    }

    private static string Requirement(JsonNode? value) => value switch
    {
        null => "",
        JsonArray a => a.Count <= 4 ? string.Join(", ", a.Select(Requirement)) : $"{a.Count} values",
        JsonObject o => string.Join(", ", o.Where(kv => !kv.Key.StartsWith('_')).Select(kv => kv.Key switch
        {
            "gte" => $"≥ {Requirement(kv.Value)}",
            "gt" => $"> {Requirement(kv.Value)}",
            "lte" => $"≤ {Requirement(kv.Value)}",
            "lt" => $"< {Requirement(kv.Value)}",
            "eq" => $"= {Requirement(kv.Value)}",
            _ => $"{kv.Key} {Requirement(kv.Value)}",
        })),
        _ => value.ToString(),
    };

    /// <summary>The flow's own value for a condition key, formatted for people.</summary>
    private static string Actual(string key, FlowFacts f, IntelFilter? intel)
    {
        var c = f.Conn;
        return key switch
        {
            "direction" => c.IsInbound ? "inbound" : "outbound",
            "protocol" => c.Protocol,
            "port" => c.Port?.ToString() ?? "none",
            "peer" => c.PeerIp,
            "peerIp" => c.PeerIp,
            "clientIp" => c.ClientIp,
            "client" => f.Label == c.ClientIp ? c.ClientIp : $"{f.Label} ({c.ClientIp})",
            "domain" => c.Domain ?? "none",
            "application" or "unclassified" => c.Application,
            "tcpState" => c.TcpState ?? "none",
            "txBytes" => IdsText.FormatBytes(c.TxBytes),
            "rxBytes" => IdsText.FormatBytes(c.RxBytes),
            "totalBytes" => IdsText.FormatBytes(c.TotalBytes),
            "rate" => $"{IdsText.FormatBytes(c.RxRate + c.TxRate)}/s",
            "connections" => c.ConnectionCount.ToString(),
            "age" => f.AgeSeconds is double a ? (a >= 3600 ? $"{a / 3600:0.#}h" : $"{a / 60:0}m") : "unknown",
            "uploadRatio" => $"{(double)c.TxBytes / Math.Max(c.RxBytes, 1):0.#}×",
            "intel" => string.Join(", ", (intel?.Apply(f.Intel) ?? f.Intel).Select(m => $"{m.FeedName} ({m.Category})").Distinct()) is { Length: > 0 } feeds ? feeds : "not listed",
            _ => "",
        };
    }

    private static IEnumerable<JsonNode?> Items(JsonNode? node, string path) =>
        node is JsonArray array && array.Count > 0 ? array : throw new IdsRuleException($"{path}: expected a non-empty array of conditions");

    public static FlowCondition And(IEnumerable<FlowCondition> conditions)
    {
        var parts = conditions.OrderBy(c => c.Cost).ToArray();
        var intel = parts.Select(c => c.Intel).FirstOrDefault(i => i != null);
        return parts.Length switch
        {
            0 => True,
            1 => parts[0],
            _ => new(f =>
            {
                foreach (var c in parts) if (!c.Test(f)) return false;
                return true;
            }, parts.Sum(c => c.Cost), intel)
            {
                Describe = string.Join(" and ", parts.Select(c => c.Describe)),
                Explain = f => parts.SelectMany(c => c.Explain(f)),
            },
        };
    }

    private static FlowCondition Or(IEnumerable<FlowCondition> conditions)
    {
        var parts = conditions.OrderBy(c => c.Cost).ToArray();
        return new(f =>
        {
            foreach (var c in parts) if (c.Test(f)) return true;
            return false;
        }, parts.Sum(c => c.Cost), parts.Select(c => c.Intel).FirstOrDefault(i => i != null))
        {
            Describe = $"any of ({string.Join(" | ", parts.Select(c => c.Describe))})",
            // The branch that actually matched is the reason; the others are noise
            Explain = f => parts.FirstOrDefault(c => c.Test(f))?.Explain(f) ?? [],
        };
    }

    // The filter of a negated intel condition says what the rule does not want; it must not drive {feeds}
    private static FlowCondition Not(FlowCondition inner) => new(f => !inner.Test(f), inner.Cost)
    {
        Describe = $"not {inner.Describe}",
        Explain = _ => [$"not {inner.Describe}"],
    };

    private static FlowCondition Direction(JsonNode? node, string path) => IdsRuleSet.String(node, path) switch
    {
        "inbound" => new(f => f.Conn.IsInbound, 1),
        "outbound" => new(f => !f.Conn.IsInbound, 1),
        _ => throw new IdsRuleException($"{path}: expected \"inbound\" or \"outbound\""),
    };

    private static FlowCondition PeerScope(JsonNode? node, string path) => IdsRuleSet.String(node, path) switch
    {
        "public" => new(f => f.PublicPeer, 2),
        "private" => new(f => !f.PublicPeer, 2),
        _ => throw new IdsRuleException($"{path}: expected \"public\" or \"private\""),
    };

    private static FlowCondition Flag(JsonNode? node, string path, Func<FlowFacts, bool> test)
    {
        var expected = IdsRuleSet.Bool(node, path) ?? throw new IdsRuleException($"{path}: must be true or false");
        return new(f => test(f) == expected, 2);
    }

    private static FlowCondition TextSet(IReadOnlyList<string> values, Func<FlowFacts, string?> field)
    {
        var set = new HashSet<string>(values, StringComparer.OrdinalIgnoreCase);
        return new(f => field(f) is { } v && set.Contains(v), 2);
    }

    /// <summary>A port number, "@list", "1000-2000" range, an array of those, or a comparison object.</summary>
    private static FlowCondition Port(JsonNode? node, string path, IdsRuleLists lists)
    {
        if (node is JsonObject) return new(NumberTest.Parse(node, path).For(f => f.Conn.Port), 1);

        var ports = new HashSet<int>();
        var ranges = new List<(int From, int To)>();
        foreach (var item in lists.Resolve(node, path))
        {
            var dash = item.IndexOf('-');
            if (dash > 0 && int.TryParse(item[..dash], out var from) && int.TryParse(item[(dash + 1)..], out var to) && from <= to)
                ranges.Add((from, to));
            else if (int.TryParse(item, out var port) && port is >= 0 and <= 65535)
                ports.Add(port);
            else
                throw new IdsRuleException($"{path}: '{item}' is not a port or a range like 1000-2000");
        }
        var rangeArray = ranges.ToArray();
        return new(f =>
        {
            if (f.Conn.Port is not int p) return false;
            if (ports.Contains(p)) return true;
            foreach (var (from, to) in rangeArray)
                if (p >= from && p <= to) return true;
            return false;
        }, 1);
    }

    private static FlowCondition Ip(IReadOnlyList<string> values, string path, Func<FlowFacts, string?> field)
    {
        var matcher = IpMatcher.Parse(values, path);
        return new(f => field(f) is { } ip && matcher.Contains(ip), 3);
    }

    /// <summary>A client by name, IP, CIDR or MAC — the forms people have at hand when writing an exception.</summary>
    private static FlowCondition Client(IReadOnlyList<string> values, string path)
    {
        var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var cidrs = new List<string>();
        foreach (var v in values)
        {
            if (v.Contains('/')) cidrs.Add(v);
            else names.Add(v);
        }
        var matcher = IpMatcher.Parse(cidrs, path);
        return new(f => names.Contains(f.Label) || names.Contains(f.Conn.ClientIp) || names.Contains(f.ClientKey)
            || (f.Conn.ClientMac != null && names.Contains(f.Conn.ClientMac))
            || (f.Conn.ClientName != null && names.Contains(f.Conn.ClientName))
            || matcher.Contains(f.Conn.ClientIp), 3);
    }

    /// <summary>A shorthand string/array is a suffix match; an object combines suffix, contains, label, labelPrefix, regex and exists.</summary>
    private static FlowCondition Domain(JsonNode? node, string path, IdsRuleLists lists)
    {
        if (node is not JsonObject obj) return Suffix(lists.Resolve(node, path));

        var parts = new List<FlowCondition>();
        foreach (var (key, value) in obj)
        {
            if (key.StartsWith('_')) continue;
            var p = $"{path}.{key}";
            parts.Add(key switch
            {
                "exists" => Flag(value, p, f => !string.IsNullOrEmpty(f.Conn.Domain)),
                "suffix" => Suffix(lists.Resolve(value, p)),
                "contains" => Contains(lists.Resolve(value, p)),
                "label" => Label(lists.Resolve(value, p), prefix: false),
                "labelPrefix" => Label(lists.Resolve(value, p), prefix: true),
                "regex" => Pattern(value, p),
                _ => throw new IdsRuleException($"{p}: unknown domain matcher (known: exists, suffix, contains, label, labelPrefix, regex)"),
            });
        }
        return And(parts);
    }

    /// <summary>Equal to an entry or a subdomain of it. Walks the name's own suffixes, so a long list costs one lookup per label.</summary>
    private static FlowCondition Suffix(IReadOnlyList<string> values)
    {
        var set = new HashSet<string>(values.Select(v => v.Trim().TrimStart('.').TrimEnd('.')), StringComparer.OrdinalIgnoreCase);
        var lookup = set.GetAlternateLookup<ReadOnlySpan<char>>();
        return new(f =>
        {
            var d = f.Conn.Domain;
            if (string.IsNullOrEmpty(d)) return false;
            var span = d.AsSpan().TrimEnd('.');
            while (true)
            {
                if (lookup.Contains(span)) return true;
                var dot = span.IndexOf('.');
                if (dot < 0) return false;
                span = span[(dot + 1)..];
            }
        }, 3);
    }

    private static FlowCondition Contains(IReadOnlyList<string> values) =>
        new(f => f.Conn.Domain is { } d && values.Any(v => d.Contains(v, StringComparison.OrdinalIgnoreCase)), 3);

    private static FlowCondition Label(IReadOnlyList<string> values, bool prefix)
    {
        var set = new HashSet<string>(values, StringComparer.OrdinalIgnoreCase);
        var lookup = set.GetAlternateLookup<ReadOnlySpan<char>>();
        return new(f =>
        {
            if (f.Conn.Domain is not { } d) return false;
            foreach (var range in d.AsSpan().Split('.'))
            {
                var label = d.AsSpan()[range];
                if (prefix)
                {
                    foreach (var v in values)
                        if (label.StartsWith(v, StringComparison.OrdinalIgnoreCase)) return true;
                }
                else if (lookup.Contains(label)) return true;
            }
            return false;
        }, 3);
    }

    private static FlowCondition Pattern(JsonNode? node, string path)
    {
        var text = IdsRuleSet.String(node, path) ?? throw new IdsRuleException($"{path}: required");
        Regex regex;
        try
        {
            regex = new Regex(text, RegexOptions.IgnoreCase | RegexOptions.CultureInvariant, TimeSpan.FromMilliseconds(20));
        }
        catch (ArgumentException ex)
        {
            throw new IdsRuleException($"{path}: invalid regex: {ex.Message}");
        }
        return new(f =>
        {
            if (f.Conn.Domain is not { } d) return false;
            try { return regex.IsMatch(d); }
            catch (RegexMatchTimeoutException) { return false; }
        }, 5);
    }

    /// <summary>true for any feed match, or {category, excludeCategory} to narrow it.</summary>
    private static FlowCondition IntelMatch(JsonNode? node, string path, IdsRuleLists lists)
    {
        IntelFilter filter;
        if (node is JsonValue v && v.TryGetValue<bool>(out var any))
        {
            if (!any) return new(f => f.Intel.Count == 0, 10);
            filter = new IntelFilter([], []);
        }
        else if (node is JsonObject obj)
        {
            foreach (var (key, _) in obj)
                if (!key.StartsWith('_') && key is not ("category" or "excludeCategory"))
                    throw new IdsRuleException($"{path}.{key}: unknown (expected category, excludeCategory)");
            filter = new IntelFilter(
                obj["category"] != null ? lists.Resolve(obj["category"], $"{path}.category") : [],
                obj["excludeCategory"] != null ? lists.Resolve(obj["excludeCategory"], $"{path}.excludeCategory") : []);
        }
        else
        {
            throw new IdsRuleException($"{path}: expected true, false or {{\"category\": [...], \"excludeCategory\": [...]}}");
        }
        return new(f => f.Intel.Any(filter.Accepts), 10, filter);
    }
}

/// <summary>A bare value means equality; an object combines gt, gte, lt, lte and eq.</summary>
internal sealed class NumberTest
{
    private readonly List<(string Op, double Value)> _checks = [];

    /// <summary>Smallest value that can pass, when the test sets a lower bound; lets callers skip work that cannot succeed.</summary>
    public double MinimumRequired { get; private set; } = double.NegativeInfinity;

    public override string ToString() => string.Join(", ", _checks.Select(c =>
        $"{c.Op switch { "gt" => ">", "gte" => "≥", "lt" => "<", "lte" => "≤", _ => "=" }} {c.Value.ToString("0.##", System.Globalization.CultureInfo.InvariantCulture)}"));

    public static NumberTest Parse(JsonNode? node, string path)
    {
        var test = new NumberTest();
        if (node is JsonObject obj)
        {
            foreach (var (op, value) in obj)
            {
                if (op.StartsWith('_')) continue;
                if (op is not ("gt" or "gte" or "lt" or "lte" or "eq"))
                    throw new IdsRuleException($"{path}.{op}: unknown comparison (expected gt, gte, lt, lte, eq)");
                test._checks.Add((op, RuleQuantity.Parse(value, $"{path}.{op}")));
            }
            if (test._checks.Count == 0) throw new IdsRuleException($"{path}: empty comparison");
        }
        else
        {
            test._checks.Add(("eq", RuleQuantity.Parse(node, path)));
        }
        test.MinimumRequired = test._checks.Where(c => c.Op is "gte" or "gt" or "eq").Select(c => c.Value).DefaultIfEmpty(double.NegativeInfinity).Max();
        return test;
    }

    public bool Matches(double? value)
    {
        if (value is not double v) return false;
        foreach (var (op, x) in _checks)
        {
            var ok = op switch
            {
                "gt" => v > x,
                "gte" => v >= x,
                "lt" => v < x,
                "lte" => v <= x,
                _ => Math.Abs(v - x) < 1e-9,
            };
            if (!ok) return false;
        }
        return true;
    }

    public Func<FlowFacts, bool> For(Func<FlowFacts, double?> field) => f => Matches(field(f));
}

/// <summary>Exact addresses and CIDR blocks, IPv4 and IPv6.</summary>
internal sealed class IpMatcher
{
    private readonly HashSet<string> _exact = new(StringComparer.OrdinalIgnoreCase);
    private readonly List<(UInt128 Start, UInt128 End)> _ranges = [];

    public static IpMatcher Parse(IReadOnlyList<string> values, string path)
    {
        var m = new IpMatcher();
        foreach (var raw in values)
        {
            var text = raw.Trim();
            var slash = text.IndexOf('/');
            if (slash < 0)
            {
                if (!IPAddress.TryParse(text, out var single)) throw new IdsRuleException($"{path}: '{text}' is not an IP address or CIDR");
                m._exact.Add(single.ToString());
                continue;
            }
            if (!IPAddress.TryParse(text[..slash], out var addr) || !int.TryParse(text[(slash + 1)..], out var prefix))
                throw new IdsRuleException($"{path}: '{text}' is not a CIDR block");
            var bits = addr.AddressFamily == System.Net.Sockets.AddressFamily.InterNetwork ? 32 : 128;
            if (prefix < 0 || prefix > bits) throw new IdsRuleException($"{path}: '{text}' has an invalid prefix length");
            var hostBits = bits - prefix;
            var mask = hostBits == 0 ? UInt128.Zero : (UInt128.One << hostBits) - 1;
            var start = IpRangeSet.ToUInt128(addr) & ~mask;
            m._ranges.Add((start, start | mask));
        }
        return m;
    }

    public bool Contains(string ip)
    {
        if (_exact.Contains(ip)) return true;
        if (_ranges.Count == 0 || !IPAddress.TryParse(ip, out var addr)) return false;
        if (addr.IsIPv4MappedToIPv6) addr = addr.MapToIPv4();
        if (_exact.Count > 0 && _exact.Contains(addr.ToString())) return true;
        var value = IpRangeSet.ToUInt128(addr);
        foreach (var (start, end) in _ranges)
            if (value >= start && value <= end) return true;
        return false;
    }
}
