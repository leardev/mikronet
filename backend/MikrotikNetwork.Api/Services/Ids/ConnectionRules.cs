using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services.Ids;

public sealed record ConnectionRuleContext(
    DateTime Now,
    Func<ActiveConnectionDto, string> Label,
    IThreatIntelLookup Intel,
    Func<string, DateTime?> FlowFirstSeen,
    IdsRuleSet? Rules = null);

/// <summary>
/// Runs the connection rules from the rules file over one router's live connection table. Pure:
/// everything it needs arrives through the rows and the context, so it is cheap to test and safe
/// to run on every poll.
/// </summary>
public static partial class ConnectionRules
{
    [GeneratedRegex(@"^(TCP|UDP|ICMP|GRE|ESP)(/\d+)?$", RegexOptions.IgnoreCase)]
    private static partial Regex UnclassifiedRegex();

    public static bool IsUnclassified(string application) => UnclassifiedRegex().IsMatch(application);

    public static string ClientKeyOf(ActiveConnectionDto c) => c.ClientMac?.ToUpperInvariant() ?? c.ClientIp;

    public static IdsEvidence Evidence(ActiveConnectionDto c, DateTime now) => new(
        now, c.ClientIp, c.PeerIp, c.Port, c.Protocol, c.Domain, c.Application,
        c.TxBytes, c.RxBytes, c.ConnectionCount, c.TcpState, c.CountryCode,
        c.IsInbound ? "inbound (port forward)" : null);

    public static IReadOnlyList<IdsFinding> Evaluate(IReadOnlyList<ActiveConnectionDto> rows, ConnectionRuleContext ctx)
    {
        var rules = ctx.Rules ?? IdsRuleSet.Default;

        // Feeds are matched once per peer endpoint, not once per flow
        var intelCache = new Dictionary<(string Ip, int? Port, string? Domain), IReadOnlyList<ThreatMatch>>();
        IReadOnlyList<ThreatMatch> IntelFor(ActiveConnectionDto c)
        {
            var key = (c.PeerIp, c.Port, c.Domain);
            if (intelCache.TryGetValue(key, out var cached)) return cached;
            var byIp = ctx.Intel.MatchIp(c.PeerIp, c.Port);
            var byDomain = c.Domain != null ? ctx.Intel.MatchDomain(c.Domain) : [];
            IReadOnlyList<ThreatMatch> matches = byDomain.Count == 0 ? byIp : byIp.Count == 0 ? byDomain : [.. byIp, .. byDomain];
            intelCache[key] = matches;
            return matches;
        }

        // Router-originated flows are the router's own business (NTP, updates, tunnels) — not a client signal
        // One key and label per client, not per flow: a busy table has thousands of flows per client
        var clients = new Dictionary<(string? Mac, string Ip), (string Key, string Label)>();
        var flows = new List<FlowFacts>(rows.Count);
        foreach (var c in rows)
        {
            if (!c.IsOpen || c.IsRouterOriginated) continue;
            if (!clients.TryGetValue((c.ClientMac, c.ClientIp), out var client))
                clients[(c.ClientMac, c.ClientIp)] = client = (ClientKeyOf(c), ctx.Label(c));
            var (clientKey, label) = client;
            double? age = ctx.FlowFirstSeen(c.Id) is DateTime first ? (ctx.Now - first).TotalSeconds : null;
            flows.Add(new FlowFacts(c, clientKey, label, age, IntelFor));
        }

        var output = new List<(ConnectionRule Rule, IdsFinding Finding)>();
        foreach (var rule in rules.ConnectionRules)
            foreach (var finding in rule.Evaluate(flows, ctx.Now))
                output.Add((rule, finding));

        // A rule can step aside for a more specific one on the same client (a sweep explains its unanswered handshakes)
        var fired = output.Select(o => (o.Rule.Id, o.Finding.ClientKey)).ToHashSet();
        return [.. output
            .Where(o => !o.Rule.SuppressedBy.Any(other => fired.Contains((other, o.Finding.ClientKey))))
            .Select(o => o.Finding)];
    }
}

/// <summary>A compiled connection rule from the rules file.</summary>
internal sealed class ConnectionRule
{
    private const int MaxEvidence = 25;

    /// <param name="AtMostCount">count and countDistinct never exceed the group's flow count, which lets a group too small to pass skip the work.</param>
    private sealed record Aggregate(string Name, Func<List<FlowFacts>, double> Compute, bool AtMostCount);

    private sealed record Case(FlowCondition When, RuleTemplate? Title, RuleTemplate? Detail, RuleSeverity? Severity, IdsSeverity? MaxSeverity);

    public required string Id { get; init; }
    public IReadOnlyList<string> SuppressedBy { get; private init; } = [];

    private FlowCondition _match = FlowCondition.True;
    private FlowCondition[] _exclude = [];
    private Func<FlowFacts, string?>[] _groupBy = [FlowFacts.TextFields["client"]];
    private string _groupByNames = "client";
    private Aggregate[] _aggregates = [];
    private (Aggregate Aggregate, NumberTest Test)[] _having = [];
    private string? _metric;
    private Func<FlowFacts, double?>? _metricField;
    private RuleSeverity _severity;
    private IdsSeverity? _maxSeverity;
    private (double AtLeast, IdsSeverity Severity)[] _escalate = [];
    private Case[] _cases = [];
    private RuleTemplate _title = null!;
    private RuleTemplate _detail = null!;
    private bool _persist = true;
    private bool _flagFlows = true;
    private IntelFilter? _intel;

    private static readonly string[] BuiltInNames =
    [
        "client", "host", "peer", "domain", "port", "protocol", "country", "asName", "application",
        "hosts", "ports", "peers", "feeds", "metric", "count",
        "txBytes", "rxBytes", "totalBytes", "rate", "connections", "age", "ageHours",
    ];

    private static readonly HashSet<string> RuleKeys =
    [
        "match", "exclude", "groupBy", "aggregate", "having", "metric", "maxSeverity", "escalate", "cases",
        "alertTitle", "detail", "suppressedBy", "persist", "flagFlows",
    ];

    public static ConnectionRule Compile(string id, RuleSeverity severity, JsonObject obj, string path, IdsRuleLists lists, IReadOnlySet<string> commonKeys)
    {
        foreach (var (key, _) in obj)
            if (!key.StartsWith('_') && !RuleKeys.Contains(key) && !commonKeys.Contains(key))
                throw new IdsRuleException($"{path}.{key}: unknown rule field (known: {string.Join(", ", commonKeys.Concat(RuleKeys))})");

        var rule = new ConnectionRule
        {
            Id = id,
            SuppressedBy = obj["suppressedBy"] != null ? lists.Resolve(obj["suppressedBy"], $"{path}.suppressedBy") : [],
        };
        rule._severity = severity;
        rule._match = obj["match"] != null ? FlowCondition.Compile(obj["match"], $"{path}.match", lists) : FlowCondition.True;
        rule._intel = rule._match.Intel;

        if (obj["exclude"] is JsonArray exclude)
            rule._exclude = [.. exclude.Select((n, i) => FlowCondition.Compile(n, $"{path}.exclude[{i}]", lists))];
        else if (obj["exclude"] is JsonObject single)
            rule._exclude = [FlowCondition.Compile(single, $"{path}.exclude", lists)];
        else if (obj["exclude"] != null)
            throw new IdsRuleException($"{path}.exclude: expected a condition or an array of conditions");

        if (obj["groupBy"] != null)
        {
            rule._groupByNames = string.Join(", ", lists.Resolve(obj["groupBy"], $"{path}.groupBy"));
            rule._groupBy = [.. lists.Resolve(obj["groupBy"], $"{path}.groupBy").Select(g =>
                FlowFacts.TextFields.TryGetValue(g, out var field) ? field
                    : throw new IdsRuleException($"{path}.groupBy: unknown field '{g}' (known: {string.Join(", ", FlowFacts.TextFields.Keys)})"))];
            if (rule._groupBy.Length is 0 or > MaxGroupBy) throw new IdsRuleException($"{path}.groupBy: name one to {MaxGroupBy} fields");
        }

        var names = new HashSet<string>(BuiltInNames, StringComparer.Ordinal);
        if (obj["aggregate"] is JsonObject aggregates)
        {
            var list = new List<Aggregate>();
            foreach (var (name, spec) in aggregates)
            {
                if (name.StartsWith('_')) continue;
                if (!names.Add(name)) throw new IdsRuleException($"{path}.aggregate.{name}: clashes with a built-in or earlier name");
                list.Add(new Aggregate(name, CompileAggregate(spec, $"{path}.aggregate.{name}", lists),
                    spec is JsonObject o && (o.ContainsKey("count") || o.ContainsKey("countDistinct"))));
            }
            rule._aggregates = [.. list];
        }
        else if (obj["aggregate"] != null)
        {
            throw new IdsRuleException($"{path}.aggregate: must be an object of named aggregations");
        }

        if (obj["having"] is JsonObject having)
        {
            rule._having = [.. having.Where(kv => !kv.Key.StartsWith('_')).Select(kv =>
                rule._aggregates.FirstOrDefault(a => a.Name == kv.Key) is { } aggregate
                    ? (aggregate, NumberTest.Parse(kv.Value, $"{path}.having.{kv.Key}"))
                    : throw new IdsRuleException($"{path}.having.{kv.Key}: not an aggregate of this rule"))];
        }
        else if (obj["having"] != null)
        {
            throw new IdsRuleException($"{path}.having: must be an object");
        }

        if (IdsRuleSet.String(obj["metric"], $"{path}.metric") is { } metric)
        {
            if (!rule._aggregates.Any(a => a.Name == metric) && !FlowFacts.NumberFields.ContainsKey(metric))
                throw new IdsRuleException($"{path}.metric: '{metric}' is neither an aggregate of this rule nor a numeric field ({string.Join(", ", FlowFacts.NumberFields.Keys)})");
            rule._metric = metric;
            rule._metricField = FlowFacts.NumberFields.GetValueOrDefault(metric);
        }

        if (obj["maxSeverity"] != null) rule._maxSeverity = RuleSeverity.ParseFixed(obj["maxSeverity"], $"{path}.maxSeverity");

        if (obj["escalate"] is JsonArray escalate)
        {
            if (rule._metric == null) throw new IdsRuleException($"{path}.escalate: needs a metric to compare");
            rule._escalate = [.. escalate.Select((n, i) => n is JsonObject e
                ? (RuleQuantity.Parse(e["gte"], $"{path}.escalate[{i}].gte"), RuleSeverity.ParseFixed(e["severity"], $"{path}.escalate[{i}].severity"))
                : throw new IdsRuleException($"{path}.escalate[{i}]: expected {{\"gte\": n, \"severity\": \"critical\"}}"))];
        }

        rule._title = RuleTemplate.Parse(IdsRuleSet.String(obj["alertTitle"], $"{path}.alertTitle")
            ?? IdsRuleSet.String(obj["title"], $"{path}.title")!, $"{path}.alertTitle", names, lists);
        rule._detail = RuleTemplate.Parse(IdsRuleSet.String(obj["detail"], $"{path}.detail")
            ?? throw new IdsRuleException($"{path}.detail: required"), $"{path}.detail", names, lists);

        if (obj["cases"] is JsonArray cases)
        {
            rule._cases = [.. cases.Select((n, i) =>
            {
                var p = $"{path}.cases[{i}]";
                if (n is not JsonObject c) throw new IdsRuleException($"{p}: must be an object");
                foreach (var (key, _) in c)
                    if (!key.StartsWith('_') && key is not ("when" or "alertTitle" or "detail" or "severity" or "maxSeverity"))
                        throw new IdsRuleException($"{p}.{key}: unknown (expected when, alertTitle, detail, severity, maxSeverity)");
                return new Case(
                    FlowCondition.Compile(c["when"], $"{p}.when", lists),
                    IdsRuleSet.String(c["alertTitle"], $"{p}.alertTitle") is { } t ? RuleTemplate.Parse(t, $"{p}.alertTitle", names, lists) : null,
                    IdsRuleSet.String(c["detail"], $"{p}.detail") is { } d ? RuleTemplate.Parse(d, $"{p}.detail", names, lists) : null,
                    IdsRuleSet.String(c["severity"], $"{p}.severity") is { } s ? RuleSeverity.Parse(s, $"{p}.severity", allowIntel: true) : null,
                    c["maxSeverity"] != null ? RuleSeverity.ParseFixed(c["maxSeverity"], $"{p}.maxSeverity") : null);
            })];
        }
        else if (obj["cases"] != null)
        {
            throw new IdsRuleException($"{path}.cases: must be an array");
        }

        rule._persist = IdsRuleSet.Bool(obj["persist"], $"{path}.persist") ?? true;
        rule._flagFlows = IdsRuleSet.Bool(obj["flagFlows"], $"{path}.flagFlows") ?? true;
        return rule;
    }

    private static Func<List<FlowFacts>, double> CompileAggregate(JsonNode? spec, string path, IdsRuleLists lists)
    {
        if (spec is not JsonObject obj || obj.Count(kv => !kv.Key.StartsWith('_')) != 1)
            throw new IdsRuleException($"{path}: expected one of {{\"count\": true}}, {{\"countDistinct\": field}}, {{\"sum\": field}}, {{\"max\": field}}, {{\"fraction\": condition}}, {{\"any\": condition}}");
        var (kind, arg) = obj.First(kv => !kv.Key.StartsWith('_'));
        var p = $"{path}.{kind}";

        Func<FlowFacts, string?> TextField() => IdsRuleSet.String(arg, p) is { } f && FlowFacts.TextFields.TryGetValue(f, out var get)
            ? get : throw new IdsRuleException($"{p}: expected one of {string.Join(", ", FlowFacts.TextFields.Keys)}");
        Func<FlowFacts, double?> NumberField() => IdsRuleSet.String(arg, p) is { } f && FlowFacts.NumberFields.TryGetValue(f, out var get)
            ? get : throw new IdsRuleException($"{p}: expected one of {string.Join(", ", FlowFacts.NumberFields.Keys)}");

        switch (kind)
        {
            case "count":
                return flows => flows.Count;
            case "countDistinct":
                var distinctField = TextField();
                return flows =>
                {
                    var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                    foreach (var f in flows)
                        if (distinctField(f) is { } v) seen.Add(v);
                    return seen.Count;
                };
            case "sum":
                var sumField = NumberField();
                return flows => flows.Sum(f => sumField(f) ?? 0);
            case "max":
                var maxField = NumberField();
                return flows => flows.Max(f => maxField(f) ?? 0);
            case "fraction":
                var fractionCond = FlowCondition.Compile(arg, p, lists);
                return flows => flows.Count == 0 ? 0 : (double)flows.Count(fractionCond.Test) / flows.Count;
            case "any":
                var anyCond = FlowCondition.Compile(arg, p, lists);
                return flows => flows.Any(anyCond.Test) ? 1 : 0;
            default:
                throw new IdsRuleException($"{p}: unknown aggregation (expected count, countDistinct, sum, max, fraction, any)");
        }
    }

    /// <summary>Up to four groupBy values; a struct so grouping a big table allocates no key strings.</summary>
    private readonly record struct GroupKey(string? A, string? B, string? C, string? D)
    {
        public override string ToString() => Count switch
        {
            1 => A ?? "-",
            2 => $"{A ?? "-"}|{B ?? "-"}",
            3 => $"{A ?? "-"}|{B ?? "-"}|{C ?? "-"}",
            _ => $"{A ?? "-"}|{B ?? "-"}|{C ?? "-"}|{D ?? "-"}",
        };
        public int Count { get; init; }
    }

    private const int MaxGroupBy = 4;

    private static readonly Dictionary<string, double> NoValues = [];

    private GroupKey KeyOf(FlowFacts f) => new(
        _groupBy[0](f),
        _groupBy.Length > 1 ? _groupBy[1](f) : null,
        _groupBy.Length > 2 ? _groupBy[2](f) : null,
        _groupBy.Length > 3 ? _groupBy[3](f) : null) { Count = _groupBy.Length };

    public List<IdsFinding> Evaluate(List<FlowFacts> flows, DateTime now)
    {
        var groups = new Dictionary<GroupKey, List<FlowFacts>>();
        foreach (var f in flows)
        {
            if (!_match.Test(f)) continue;
            if (IsExcluded(f)) continue;
            var key = KeyOf(f);
            if (!groups.TryGetValue(key, out var group)) groups[key] = group = [];
            group.Add(f);
        }

        var findings = new List<IdsFinding>();
        foreach (var (key, group) in groups)
            if (Build(key, group, now) is { } finding)
                findings.Add(finding);
        return findings;
    }

    private bool IsExcluded(FlowFacts f)
    {
        foreach (var x in _exclude)
            if (x.Test(f)) return true;
        return false;
    }

    private IdsFinding? Build(GroupKey groupKey, List<FlowFacts> group, DateTime now)
    {
        // Most groups fail "having" (one flow to one peer is no port scan): reject them before
        // computing anything, and compute the rest only for groups that pass
        foreach (var (aggregate, test) in _having)
            if (aggregate.AtMostCount && test.MinimumRequired > group.Count) return null;
        var values = _aggregates.Length == 0 ? NoValues : new Dictionary<string, double>(_aggregates.Length, StringComparer.Ordinal);
        foreach (var (aggregate, test) in _having)
        {
            var value = aggregate.Compute(group);
            if (!test.Matches(value)) return null;
            values[aggregate.Name] = value;
        }
        foreach (var a in _aggregates)
            if (!values.ContainsKey(a.Name)) values[a.Name] = a.Compute(group);

        double? metric = _metric == null ? null
            : values.TryGetValue(_metric, out var m) ? m
            : group.Max(f => _metricField!(f) ?? 0);

        var ordered = group.Count == 1 ? group : group
            .OrderByDescending(f => f.Conn.ConnectionCount)
            .ThenByDescending(f => f.Conn.TotalBytes)
            .ThenBy(f => f.Conn.Port)
            .ToList();

        Case? matched = null;
        var rep = ordered[0];
        foreach (var c in _cases)
        {
            if (ordered.FirstOrDefault(c.When.Test) is not { } hit) continue;
            matched = c;
            rep = hit;
            break;
        }

        // The reason, in the style of the classifier's explanation: matched conditions with the
        // representative flow's values, then the group thresholds and any severity adjustment
        var why = new List<string>(_match.Explain(rep));
        if (group.Count > 1) why.Add($"{group.Count} flows grouped by {_groupByNames}");
        foreach (var (aggregate, test) in _having)
            why.Add($"{aggregate.Name} {values[aggregate.Name]:0.##} {test}");
        if (matched != null) why.Add($"case {matched.When.Describe}");

        var fromIntel = (matched?.Severity ?? _severity).FromIntel;
        var severity = (matched?.Severity ?? _severity) is { FromIntel: false, Fixed: var fixedSeverity }
            ? fixedSeverity!.Value
            : group.SelectMany(IntelMatches).Select(x => x.Severity).DefaultIfEmpty(IdsSeverity.Warning).Max();
        if (fromIntel) why.Add($"severity {severity.ToString().ToLowerInvariant()} from the worst matching feed");
        foreach (var (atLeast, raised) in _escalate)
        {
            if (metric < atLeast || raised <= severity) continue;
            severity = raised;
            why.Add($"escalated to {raised.ToString().ToLowerInvariant()}: {_metric} {metric:0.##} ≥ {atLeast:0.##}");
        }
        if ((matched?.MaxSeverity ?? _maxSeverity) is IdsSeverity cap && severity > cap)
        {
            severity = cap;
            why.Add($"capped at {cap.ToString().ToLowerInvariant()}");
        }

        object? Resolve(string name)
        {
            if (values.TryGetValue(name, out var v)) return v;
            return name switch
            {
                "client" => rep.Label,
                "host" => group.FirstOrDefault(f => f.Conn.PeerIp == rep.Conn.PeerIp && f.Conn.Domain != null)?.Conn.Domain ?? rep.Conn.PeerIp,
                "peer" => rep.Conn.PeerIp,
                "domain" => rep.Conn.Domain,
                "port" => rep.Conn.Port is int p ? (long)p : null,
                "protocol" => rep.Conn.Protocol,
                "country" => rep.Conn.CountryName,
                "asName" => rep.Conn.AsName,
                "application" => rep.Conn.Application,
                "hosts" => Distinct(ordered.Select(f => f.Conn.Domain ?? f.Conn.PeerIp)),
                "ports" => (IReadOnlyList<string>)[.. group.Where(f => f.Conn.Port != null).Select(f => f.Conn.Port!.Value).Distinct().Order().Select(p => p.ToString())],
                "peers" => Distinct(ordered.Select(f => f.Conn.PeerIp)),
                "feeds" => Distinct(group.SelectMany(IntelMatches).Select(x => x.FeedName)),
                "metric" => metric,
                "count" => (long)group.Count,
                "age" => group.Max(f => f.AgeSeconds),
                "ageHours" => group.Max(f => f.AgeSeconds) / 3600,
                "txBytes" or "rxBytes" or "totalBytes" or "rate" or "connections" => group.Sum(f => FlowFacts.NumberFields[name](f) ?? 0),
                _ => null,
            };
        }

        var first = group[0];
        // Identity fields are filled when the whole group agrees on them, so a mute on the incident is as narrow as the evidence
        var clientKey = Uniform(group, f => f.ClientKey);
        return new IdsFinding($"{Id}|{groupKey}", Id, severity,
            (matched?.Title ?? _title).Render(Resolve),
            (matched?.Detail ?? _detail).Render(Resolve))
        {
            DeviceId = first.Conn.DeviceId,
            ClientKey = clientKey,
            ClientIp = clientKey != null ? first.Conn.ClientIp : null,
            ClientMac = clientKey != null ? first.Conn.ClientMac?.ToUpperInvariant() : null,
            PeerIp = Uniform(group, f => f.Conn.PeerIp),
            PeerDomain = Uniform(group, f => f.Conn.Domain),
            Port = group.All(f => f.Conn.Port == first.Conn.Port) ? first.Conn.Port : null,
            SourcePort = group.All(f => f.Conn.SourcePort == first.Conn.SourcePort) ? first.Conn.SourcePort : null,
            Protocol = Uniform(group, f => f.Conn.Protocol)?.ToUpperInvariant(),
            Inbound = group.All(f => f.Conn.IsInbound == first.Conn.IsInbound) ? first.Conn.IsInbound : null,
            Metric = metric,
            Why = why,
            Persist = _persist,
            FlowIds = !_flagFlows ? [] : group.Count == 1 ? [first.Conn.Id] : [.. group.Select(f => f.Conn.Id)],
            Evidence = [.. ordered.Take(MaxEvidence).Select(f => ConnectionRules.Evidence(f.Conn, now))],
        };
    }

    private IEnumerable<ThreatMatch> IntelMatches(FlowFacts f) => _intel?.Apply(f.Intel) ?? f.Intel;

    private static IReadOnlyList<string> Distinct(IEnumerable<string> items) => [.. items.Distinct(StringComparer.OrdinalIgnoreCase)];

    private static string? Uniform(List<FlowFacts> group, Func<FlowFacts, string?> field)
    {
        var value = field(group[0]);
        if (value == null) return null;
        for (var i = 1; i < group.Count; i++)
            if (!string.Equals(field(group[i]), value, StringComparison.OrdinalIgnoreCase)) return null;
        return value;
    }
}
