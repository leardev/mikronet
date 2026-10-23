using System.Collections.Concurrent;
using System.Text.Json;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Turns a connection (protocol, destination port, ASN, resolved hostname) into an application name.
///
/// All signatures live in Data/app-signatures.json and are compiled into a single flat list of rules.
/// A rule matches only when *every* condition it declares matches; its score is the sum of the weights
/// of those conditions, so a rule combining several signals always beats a single-signal rule
/// (e.g. "Apple ASN + TCP/5223" beats both "Apple ASN" and "TCP/5223"). The highest scoring rule wins.
///
/// Classification is a pure function of its inputs — calling it again once reverse DNS data has
/// arrived produces the final answer, so callers never chain "refinement" steps.
/// </summary>
public static class ApplicationClassifier
{
    /// <summary>A rule that matched, with its score and the evidence that made it match.</summary>
    public sealed record Candidate(string App, int Score, string Source, IReadOnlyList<string> Evidence);

    /// <summary>Classification outcome including the runner-up rules (for debugging).</summary>
    public sealed record Result(string App, string Source, IReadOnlyList<Candidate> Candidates);

    // --- Signal weights: a rule's score is the sum of the conditions it declares ---
    private const int PortWeight = 600;          // a port that identifies a service (22, 53, 3306, ...)
    private const int GenericPortWeight = 50;    // a port everything uses (80, 443, 8080, ...)
    private const int DomainWeight = 500;        // + length of the matched fragment (capped)
    private const int HostKeywordWeight = 400;   // + length of the matched keyword (capped)
    private const int AsDomainWeight = 300;
    private const int AsNameWeight = 200;
    private const int ProtocolOnlyWeight = 20;
    private const int CdnOriginPenalty = 60;     // matched the origin embedded in a CDN wrapper hostname
    private const int BrandLabelPenalty = 120;   // matched only the brand label of a CDN wrapper
    private const int ReverseDnsPenalty = 75;    // hostname came from a PTR record, not from what the client resolved
    private const int MaxFragmentBonus = 40;
    private const int MinBrandLabelLength = 4;
    private const int MaxCacheEntries = 50_000;

    private sealed class Rule
    {
        public required string App { get; init; }
        public string[] Protocols { get; init; } = [];
        public int[] Ports { get; init; } = [];
        public (int From, int To)[] Ranges { get; init; } = [];
        public int[] SrcPorts { get; init; } = [];
        public bool Generic { get; init; }
        public string[] AsDomains { get; init; } = [];
        public string[] AsNames { get; init; } = [];
        public string[] Domains { get; init; } = [];
        public string[] HostContains { get; init; } = [];
        public int? Weight { get; init; }
        public string Source { get; init; } = "rules";
        /// <summary>Declaration order in the signature file — the tie-breaker between equally scored rules.</summary>
        public int Order { get; set; }

        public bool HasPorts => Ports.Length > 0 || Ranges.Length > 0;
        public bool HasSrcPorts => SrcPorts.Length > 0;
        public bool HasAnyCondition =>
            HasPorts || HasSrcPorts || Protocols.Length > 0 || AsDomains.Length > 0 ||
            AsNames.Length > 0 || Domains.Length > 0 || HostContains.Length > 0;
    }

    private readonly record struct Ctx(string Proto, int Port, int SrcPort, string? AsDomain, string? AsNameUpper, string? Host, string? Origin, bool HostFromPtr);

    private static List<Rule> _rules = [];

    // Rules are bucketed by their most selective condition so a single connection only evaluates
    // the handful of rules that can possibly match instead of the whole set.
    private static Dictionary<string, List<Rule>> _byDomainFragment = new(StringComparer.Ordinal);
    private static Dictionary<string, List<Rule>> _byAsDomain = new(StringComparer.Ordinal);
    private static Dictionary<int, List<Rule>> _byPort = [];
    private static Dictionary<int, List<Rule>> _bySrcPort = [];
    private static List<Rule> _portRangeRules = [];
    private static List<Rule> _asNameRules = [];
    private static List<Rule> _unindexedRules = [];

    private static Dictionary<string, string> _portlessProtocols = new(StringComparer.OrdinalIgnoreCase);
    private static string[] _cdnSuffixes = [];
    private static ConcurrentDictionary<CacheKey, string> _cache = new();
    private static ConcurrentDictionary<string, Rule[]> _asNameMatches = new(StringComparer.Ordinal);
    // ConcurrentDictionary.Count locks the whole table, so the sizes are tracked separately
    private static int _cacheSize;
    private static int _asNameCacheSize;

    private readonly record struct CacheKey(string Proto, int Port, int SrcPort, string? AsName, string? AsDomain, string? Host, bool HostFromPtr);

    // ---------------------------------------------------------------------
    // Loading
    // ---------------------------------------------------------------------

    /// <summary>Load the signature file. Call once at application startup.</summary>
    public static void LoadSignatures(string jsonPath)
    {
        if (!File.Exists(jsonPath))
        {
            Console.WriteLine($"[ApplicationClassifier] Signatures file not found: {jsonPath}");
            return;
        }

        var json = File.ReadAllText(jsonPath);
        using var doc = JsonDocument.Parse(json, new JsonDocumentOptions { CommentHandling = JsonCommentHandling.Skip });
        var root = doc.RootElement;

        var rules = new List<Rule>();

        // Explicit multi-signal rules
        if (root.TryGetProperty("rules", out var explicitRules) && explicitRules.ValueKind == JsonValueKind.Array)
        {
            foreach (var r in explicitRules.EnumerateArray())
                AddRule(rules, ParseRule(r, "rules"));
        }

        // Shorthand: port/protocol -> app
        if (root.TryGetProperty("portRules", out var portSection) &&
            portSection.TryGetProperty("rules", out var portRules))
        {
            foreach (var r in portRules.EnumerateArray())
                AddRule(rules, ParseRule(r, "portRules"));
        }

        // Shorthand: app -> hostname fragments
        if (root.TryGetProperty("domainPatterns", out var domainPatterns))
        {
            foreach (var prop in domainPatterns.EnumerateObject())
            {
                if (prop.Name.StartsWith('_')) continue;
                AddRule(rules, new Rule
                {
                    App = prop.Name,
                    Domains = prop.Value.EnumerateArray().Select(e => e.GetString()!.ToLowerInvariant()).ToArray(),
                    Source = "domainPatterns",
                });
            }
        }

        // Shorthand: AS domain -> app
        if (root.TryGetProperty("asDomains", out var asDomains))
        {
            foreach (var prop in asDomains.EnumerateObject())
            {
                if (prop.Name.StartsWith('_')) continue;
                AddRule(rules, new Rule
                {
                    App = prop.Value.GetString()!,
                    AsDomains = [prop.Name.ToLowerInvariant()],
                    Source = "asDomains",
                });
            }
        }

        // Shorthand: AS name substring -> app
        if (root.TryGetProperty("asNameKeywords", out var asNameKw))
        {
            foreach (var prop in asNameKw.EnumerateObject())
            {
                if (prop.Name.StartsWith('_')) continue;
                AddRule(rules, new Rule
                {
                    App = prop.Value.GetString()!,
                    AsNames = [prop.Name.ToUpperInvariant()],
                    Source = "asNameKeywords",
                });
            }
        }

        // Protocols that carry no port
        if (root.TryGetProperty("portlessProtocols", out var portlessSection) &&
            portlessSection.TryGetProperty("map", out var portlessMap))
        {
            var dict = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (var prop in portlessMap.EnumerateObject())
            {
                if (prop.Name.StartsWith('_')) continue;
                dict[prop.Name] = prop.Value.GetString()!;
            }
            _portlessProtocols = dict;
        }

        if (root.TryGetProperty("cdnSuffixes", out var cdnSection) &&
            cdnSection.TryGetProperty("suffixes", out var cdnArr))
        {
            _cdnSuffixes = cdnArr.EnumerateArray().Select(e => e.GetString()!.ToLowerInvariant()).ToArray();
        }

        _rules = rules;
        BuildIndex(rules);
        _cache = new ConcurrentDictionary<CacheKey, string>();
        _asNameMatches = new ConcurrentDictionary<string, Rule[]>(StringComparer.Ordinal);
        Volatile.Write(ref _cacheSize, 0);
        Volatile.Write(ref _asNameCacheSize, 0);

        Console.WriteLine($"[ApplicationClassifier] Compiled {_rules.Count} rules " +
                          $"({_rules.Count(r => r.Source == "rules")} explicit), " +
                          $"{_portlessProtocols.Count} portless protocols, {_cdnSuffixes.Length} CDN suffixes");
    }

    /// <summary>
    /// Bucket every rule by exactly one condition, picked most-selective-first. A rule is only ever
    /// reached through that bucket, and all of its other conditions are still verified when scoring.
    /// </summary>
    private static void BuildIndex(List<Rule> rules)
    {
        var byDomain = new Dictionary<string, List<Rule>>(StringComparer.Ordinal);
        var byAsDomain = new Dictionary<string, List<Rule>>(StringComparer.Ordinal);
        var byPort = new Dictionary<int, List<Rule>>();
        var bySrcPort = new Dictionary<int, List<Rule>>();
        var ranges = new List<Rule>();
        var asNames = new List<Rule>();
        var unindexed = new List<Rule>();

        foreach (var rule in rules)
        {
            // Wildcard fragments are substring matches and cannot be keyed by domain suffix
            var indexableDomains = rule.Domains.Length > 0 && Array.TrueForAll(rule.Domains, d => d.Length > 0 && d[0] != '*');

            if (indexableDomains)
            {
                foreach (var fragment in rule.Domains)
                    Add(byDomain, fragment, rule);
            }
            else if (rule.AsDomains.Length > 0)
            {
                foreach (var asDomain in rule.AsDomains)
                    Add(byAsDomain, asDomain, rule);
            }
            else if (rule.Ranges.Length > 0)
            {
                ranges.Add(rule);
            }
            else if (rule.Ports.Length > 0)
            {
                foreach (var port in rule.Ports)
                    Add(byPort, port, rule);
            }
            else if (rule.SrcPorts.Length > 0)
            {
                foreach (var srcPort in rule.SrcPorts)
                    Add(bySrcPort, srcPort, rule);
            }
            else if (rule.AsNames.Length > 0)
            {
                asNames.Add(rule);
            }
            else
            {
                unindexed.Add(rule);
            }
        }

        _byDomainFragment = byDomain;
        _byAsDomain = byAsDomain;
        _byPort = byPort;
        _bySrcPort = bySrcPort;
        _portRangeRules = ranges;
        _asNameRules = asNames;
        _unindexedRules = unindexed;

        static void Add<TKey>(Dictionary<TKey, List<Rule>> index, TKey key, Rule rule) where TKey : notnull
        {
            if (!index.TryGetValue(key, out var list))
                index[key] = list = [];
            list.Add(rule);
        }
    }

    private static void AddRule(List<Rule> rules, Rule rule)
    {
        if (!rule.HasAnyCondition) return;
        rule.Order = rules.Count;
        rules.Add(rule);
    }

    private static Rule ParseRule(JsonElement e, string source) => new()
    {
        App = e.GetProperty("app").GetString()!,
        Protocols = StringArray(e, "protocols", upper: true),
        Ports = e.TryGetProperty("ports", out var ports)
            ? ports.EnumerateArray().Select(p => p.GetInt32()).ToArray()
            : [],
        Ranges = e.TryGetProperty("ranges", out var ranges)
            ? ranges.EnumerateArray()
                    .Select(r => r.EnumerateArray().Select(x => x.GetInt32()).ToArray())
                    .Select(r => (r[0], r[1])).ToArray()
            : [],
        SrcPorts = e.TryGetProperty("srcPorts", out var srcPorts)
            ? srcPorts.EnumerateArray().Select(p => p.GetInt32()).ToArray()
            : [],
        Generic = e.TryGetProperty("generic", out var generic) && generic.GetBoolean(),
        AsDomains = StringArray(e, "asDomains"),
        AsNames = StringArray(e, "asNameContains", upper: true),
        Domains = StringArray(e, "domains"),
        HostContains = StringArray(e, "hostContains"),
        Weight = e.TryGetProperty("weight", out var weight) ? weight.GetInt32() : null,
        Source = source,
    };

    private static string[] StringArray(JsonElement e, string name, bool upper = false) =>
        e.TryGetProperty(name, out var arr) && arr.ValueKind == JsonValueKind.Array
            ? arr.EnumerateArray()
                 .Select(x => upper ? x.GetString()!.ToUpperInvariant() : x.GetString()!.ToLowerInvariant())
                 .ToArray()
            : [];

    // ---------------------------------------------------------------------
    // Classification
    // ---------------------------------------------------------------------

    /// <summary>
    /// Classify a connection. Pass everything that is known — ASN and hostname are optional and
    /// simply make the result more specific. Set <paramref name="hostnameFromReverseDns"/> when the
    /// hostname comes from a PTR record instead of the name the client actually resolved: such names
    /// belong to the hoster more often than to the service, so they count as weaker evidence.
    /// <paramref name="sourcePort"/> is the client's local (ephemeral) port — useful for services that
    /// pin a fixed source port instead of a destination port (e.g. some UDP-based game protocols).
    /// </summary>
    public static string Classify(string protocol, int? port, string? asName = null,
        string? asDomain = null, string? hostname = null, bool hostnameFromReverseDns = false,
        int? sourcePort = null)
    {
        var proto = ToUpperIfNeeded(protocol);
        var p = port is > 0 ? port.Value : 0;
        var sp = sourcePort is > 0 ? sourcePort.Value : 0;
        var key = new CacheKey(proto, p, sp, asName, asDomain, hostname, hostnameFromReverseDns);
        if (_cache.TryGetValue(key, out var cached)) return cached;

        var app = IsDiagnostic(proto) ? Fallback(proto, 0)
            : SelectBest(BuildContext(proto, p, sp, asName, asDomain, hostname, hostnameFromReverseDns), null).Rule?.App ?? Fallback(proto, p);

        if (Volatile.Read(ref _cacheSize) >= MaxCacheEntries)
        {
            _cache.Clear();
            Volatile.Write(ref _cacheSize, 0);
        }
        if (_cache.TryAdd(key, app)) Interlocked.Increment(ref _cacheSize);
        return app;
    }

    /// <summary>Classify and return the matching rules with their scores, for troubleshooting.</summary>
    public static Result Explain(string protocol, int? port, string? asName = null,
        string? asDomain = null, string? hostname = null, int maxCandidates = 10,
        bool hostnameFromReverseDns = false, int? sourcePort = null)
    {
        var proto = ToUpperIfNeeded(protocol);
        var p = port is > 0 ? port.Value : 0;
        var sp = sourcePort is > 0 ? sourcePort.Value : 0;
        if (IsDiagnostic(proto)) return new Result(Fallback(proto, 0), "diagnostic", []);
        var ctx = BuildContext(proto, p, sp, asName, asDomain, hostname, hostnameFromReverseDns);

        var candidates = new List<Candidate>();
        var best = SelectBest(ctx, candidates);

        var ordered = candidates
            .OrderByDescending(c => c.Score)
            .Take(Math.Max(1, maxCandidates))
            .ToList();

        return best.Rule is null
            ? new Result(Fallback(proto, p), "fallback", ordered)
            : new Result(best.Rule.App, best.Rule.Source, ordered);
    }

    /// <summary>Classify using the port/protocol alone. Returns null when no port rule matches.</summary>
    internal static string? ClassifyByPort(string proto, int port) =>
        SelectBest(new Ctx(ToUpperIfNeeded(proto), port, 0, null, null, null, null, false), null).Rule?.App;

    private static Ctx BuildContext(string proto, int port, int srcPort, string? asName, string? asDomain, string? hostname, bool hostFromPtr)
    {
        var host = string.IsNullOrWhiteSpace(hostname) ? null : ToLowerIfNeeded(hostname.Trim().TrimEnd('.'));
        return new Ctx(
            proto,
            port,
            srcPort,
            string.IsNullOrWhiteSpace(asDomain) ? null : ToLowerIfNeeded(asDomain.Trim()),
            string.IsNullOrWhiteSpace(asName) ? null : ToUpperIfNeeded(asName),
            host,
            host is null ? null : ExtractCdnOrigin(host),
            hostFromPtr);
    }

    // Reverse DNS names arrive lowercase and AS names uppercase nearly every time, so the re-casing
    // (and the allocation that comes with it) is skipped unless the input really needs it.
    private static string ToLowerIfNeeded(string value)
    {
        foreach (var c in value)
            if (char.IsUpper(c)) return value.ToLowerInvariant();
        return value;
    }

    private static string ToUpperIfNeeded(string value)
    {
        foreach (var c in value)
            if (char.IsLower(c)) return value.ToUpperInvariant();
        return value;
    }

    private static BestMatch SelectBest(in Ctx ctx, List<Candidate>? collect)
    {
        var best = new BestMatch();

        Evaluate(_unindexedRules, ctx, ref best, collect);
        Evaluate(_portRangeRules, ctx, ref best, collect);

        if (ctx.Port > 0 && _byPort.TryGetValue(ctx.Port, out var portRules))
            Evaluate(portRules, ctx, ref best, collect);

        if (ctx.SrcPort > 0 && _bySrcPort.TryGetValue(ctx.SrcPort, out var srcPortRules))
            Evaluate(srcPortRules, ctx, ref best, collect);

        if (ctx.AsDomain is not null && _byAsDomain.TryGetValue(ctx.AsDomain, out var asRules))
            Evaluate(asRules, ctx, ref best, collect);

        // AS names are substrings and cannot be indexed, but the set of ASNs seen is small,
        // so the matching keyword rules are resolved once per AS name.
        if (ctx.AsNameUpper is not null && _asNameRules.Count > 0)
        {
            if (!_asNameMatches.TryGetValue(ctx.AsNameUpper, out var matches))
            {
                var name = ctx.AsNameUpper;
                matches = _asNameRules.Where(r => Array.Exists(r.AsNames, n => name.Contains(n, StringComparison.Ordinal))).ToArray();

                if (Volatile.Read(ref _asNameCacheSize) >= MaxCacheEntries)
                {
                    _asNameMatches.Clear();
                    Volatile.Write(ref _asNameCacheSize, 0);
                }
                if (_asNameMatches.TryAdd(name, matches)) Interlocked.Increment(ref _asNameCacheSize);
            }

            foreach (var rule in matches)
                Score(rule, ctx, ref best, collect);
        }

        if (ctx.Host is not null)
        {
            // A rule can be reachable through several of its own fragments ("apple.com" and
            // "push.apple.com" for the same hostname), so already scored rules are skipped.
            var scored = new List<Rule>(4);
            EvaluateDomainRules(ctx.Host, scored, ctx, ref best, collect);
            if (ctx.Origin is not null)
                EvaluateDomainRules(ctx.Origin, scored, ctx, ref best, collect);
        }

        return best;
    }

    private struct BestMatch
    {
        public Rule? Rule;
        public int Score;
    }

    private static void Evaluate(List<Rule> rules, in Ctx ctx, ref BestMatch best, List<Candidate>? collect)
    {
        foreach (var rule in rules)
            Score(rule, ctx, ref best, collect);
    }

    /// <summary>Look the hostname up under every one of its domain suffixes: a.b.example.com, b.example.com, example.com, com.</summary>
    private static void EvaluateDomainRules(string hostname, List<Rule> scored, in Ctx ctx, ref BestMatch best, List<Candidate>? collect)
    {
        var lookup = _byDomainFragment.GetAlternateLookup<ReadOnlySpan<char>>();
        var start = 0;
        while (true)
        {
            if (lookup.TryGetValue(hostname.AsSpan(start), out var rules))
            {
                foreach (var rule in rules)
                {
                    if (scored.Contains(rule)) continue;
                    scored.Add(rule);
                    Score(rule, ctx, ref best, collect);
                }
            }

            var dot = hostname.IndexOf('.', start);
            if (dot < 0) break;
            start = dot + 1;
        }
    }

    private static void Score(Rule rule, in Ctx ctx, ref BestMatch best, List<Candidate>? collect)
    {
        // Evidence strings are only interesting for /traffic/classify, so they are not built while polling
        var evidence = collect is null ? null : new List<string>(4);
        if (!TryScore(rule, ctx, evidence, out var score)) return;

        collect?.Add(new Candidate(rule.App, score, rule.Source, evidence ?? []));

        // Ties go to the rule declared first: explicit rules are loaded before the shorthand sections
        if (best.Rule is null || score > best.Score || (score == best.Score && rule.Order < best.Rule.Order))
        {
            best.Rule = rule;
            best.Score = score;
        }
    }

    private static bool TryScore(Rule rule, in Ctx ctx, List<string>? evidence, out int score)
    {
        score = 0;

        if (rule.Protocols.Length > 0 && Array.IndexOf(rule.Protocols, ctx.Proto) < 0) return false;

        if (rule.HasPorts)
        {
            if (ctx.Port <= 0 || !MatchesPort(rule, ctx.Port)) return false;
            score += rule.Generic ? GenericPortWeight : PortWeight;
            evidence?.Add($"port {ctx.Proto}/{ctx.Port}");
        }
        else if (rule.HasSrcPorts)
        {
            if (ctx.SrcPort <= 0 || Array.IndexOf(rule.SrcPorts, ctx.SrcPort) < 0) return false;
            score += rule.Generic ? GenericPortWeight : PortWeight;
            evidence?.Add($"srcPort {ctx.Proto}/{ctx.SrcPort}");
        }
        else if (rule.Protocols.Length > 0)
        {
            score += ProtocolOnlyWeight;
            evidence?.Add($"protocol {ctx.Proto}");
        }

        if (rule.AsDomains.Length > 0)
        {
            if (ctx.AsDomain is null || Array.IndexOf(rule.AsDomains, ctx.AsDomain) < 0) return false;
            score += AsDomainWeight;
            evidence?.Add($"asDomain {ctx.AsDomain}");
        }

        if (rule.AsNames.Length > 0)
        {
            if (ctx.AsNameUpper is null) return false;
            string? hit = null;
            foreach (var name in rule.AsNames)
            {
                if (!ctx.AsNameUpper.Contains(name, StringComparison.Ordinal)) continue;
                hit = name;
                break;
            }
            if (hit is null) return false;
            score += AsNameWeight;
            evidence?.Add($"asName ~ {hit}");
        }

        if (rule.HostContains.Length > 0)
        {
            if (ctx.Host is null) return false;
            string? hit = null;
            foreach (var keyword in rule.HostContains)
            {
                if (!ctx.Host.Contains(keyword, StringComparison.Ordinal) &&
                    !(ctx.Origin?.Contains(keyword, StringComparison.Ordinal) ?? false)) continue;
                hit = keyword;
                break;
            }
            if (hit is null) return false;
            // Longer keywords are more specific: "push.apple" beats "apple"
            score += HostKeywordWeight + Math.Min(hit.Length, MaxFragmentBonus);
            if (ctx.HostFromPtr) score -= ReverseDnsPenalty;
            evidence?.Add($"host ~ {hit}{(ctx.HostFromPtr ? " (PTR)" : "")}");
        }

        if (rule.Domains.Length > 0)
        {
            if (!TryScoreDomains(rule.Domains, ctx, out var domainScore, out var fragment)) return false;
            score += domainScore;
            evidence?.Add($"domain {fragment}{(ctx.HostFromPtr ? " (PTR)" : "")}");
        }

        if (rule.Weight is { } fixedWeight) score = fixedWeight;
        return true;
    }

    private static bool MatchesPort(Rule rule, int port)
    {
        if (Array.IndexOf(rule.Ports, port) >= 0) return true;
        foreach (var (from, to) in rule.Ranges)
            if (port >= from && port <= to) return true;
        return false;
    }

    /// <summary>
    /// Score a hostname against a rule's domain fragments. The longest matching fragment wins so that
    /// "threads.instagram.com" beats "instagram.com". Matching the origin embedded in a CDN wrapper
    /// hostname scores lower than a direct match.
    /// </summary>
    private static bool TryScoreDomains(string[] fragments, in Ctx ctx, out int score, out string fragment)
    {
        score = -1;
        fragment = "";
        if (ctx.Host is null) return false;

        foreach (var f in fragments)
        {
            int candidate;
            if (MatchesDomain(ctx.Host, f))
            {
                candidate = DomainWeight + Math.Min(f.Length, MaxFragmentBonus);
            }
            else if (ctx.Origin is not null && MatchesDomain(ctx.Origin, f))
            {
                candidate = DomainWeight + Math.Min(f.Length, MaxFragmentBonus) - CdnOriginPenalty;
            }
            else if (ctx.Origin is not null && MatchesBrandLabel(ctx.Origin, f, out var brandLength))
            {
                candidate = DomainWeight + Math.Min(brandLength, MaxFragmentBonus) - BrandLabelPenalty;
            }
            else continue;

            if (candidate > score)
            {
                score = candidate;
                fragment = f;
            }
        }

        if (score >= 0 && ctx.HostFromPtr) score -= ReverseDnsPenalty;
        return score >= 0;
    }

    /// <summary>
    /// Domain match: a pattern starting with '*' is a substring match, otherwise a suffix match.
    /// "t.co" matches "t.co" and "foo.t.co" but not "reddit.co".
    /// "*speedtest." matches "speedtest.wol.example.de".
    /// </summary>
    private static bool MatchesDomain(string hostname, string pattern)
    {
        if (pattern.Length > 0 && pattern[0] == '*')
            return hostname.AsSpan().Contains(pattern.AsSpan(1), StringComparison.Ordinal);

        if (hostname.Length == pattern.Length)
            return hostname.Equals(pattern, StringComparison.Ordinal);

        return hostname.Length > pattern.Length &&
               hostname[hostname.Length - pattern.Length - 1] == '.' &&
               hostname.EndsWith(pattern, StringComparison.Ordinal);
    }

    /// <summary>
    /// CDN wrappers swallow the origin's TLD (e.g. "media.amazon" from "media.amazon.com.cdn.example"),
    /// so match the brand label of a pattern ("amazon" from "amazon.com") against the extracted origin.
    /// </summary>
    private static bool MatchesBrandLabel(string origin, string pattern, out int brandLength)
    {
        brandLength = 0;
        if (pattern.Length == 0 || pattern[0] == '*') return false;

        var dot = pattern.LastIndexOf('.');
        if (dot <= 0) return false;

        var brand = pattern[..dot];
        if (brand.Length < MinBrandLabelLength) return false;

        var match = origin.Equals(brand, StringComparison.Ordinal) ||
                    (origin.Length > brand.Length &&
                     origin[origin.Length - brand.Length - 1] == '.' &&
                     origin.EndsWith(brand, StringComparison.Ordinal));

        if (match) brandLength = brand.Length;
        return match;
    }

    /// <summary>
    /// "video.twimg.com.cdn.cloudflare.net" → "video.twimg.com". Null when not a known CDN wrapper.
    /// </summary>
    private static string? ExtractCdnOrigin(string hostname)
    {
        foreach (var suffix in _cdnSuffixes)
        {
            if (hostname.Length > suffix.Length && hostname.EndsWith(suffix, StringComparison.Ordinal))
                return hostname[..^suffix.Length];
        }
        return null;
    }

    /// <summary>
    /// ICMP is ping, traceroute and error reporting about other traffic — never an application of
    /// its own. Matching it by peer would name every ping after whoever hosts the target (a RIPE
    /// Atlas anchor on Anexia's network became "TeamViewer").
    /// </summary>
    private static bool IsDiagnostic(string proto) => proto is "ICMP" or "ICMPV6" or "IPV6-ICMP";

    /// <summary>
    /// No rule matched. Unknown ports keep their protocol/port label instead of a nondescript
    /// bucket, so the traffic views show exactly which signature is missing.
    /// </summary>
    private static string Fallback(string proto, int port)
    {
        if (port <= 0)
            return _portlessProtocols.TryGetValue(proto, out var byProto) ? byProto : proto;

        return $"{proto}/{port}";
    }
}
