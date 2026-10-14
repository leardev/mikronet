using System.Globalization;
using System.Text;
using static MikrotikNetwork.Api.Services.Ids.IdsText;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>
/// Incident titles and details from the rules file: literal text with {name} or {name|format}
/// placeholders. Names and formats are checked when the file loads, so a typo fails the reload
/// instead of rendering "{clinet}" into every incident.
/// </summary>
internal sealed class RuleTemplate
{
    private sealed record Placeholder(string Name, string? Format, string? Arg, string? Arg2);

    private static readonly string[] Formats = ["bytes", "rate", "n", "list", "paren", "ports", "hours", "map", "colon"];

    private readonly List<object> _parts = [];
    private readonly IdsRuleLists _lists;

    private RuleTemplate(IdsRuleLists lists) => _lists = lists;

    public static RuleTemplate Parse(string text, string path, IReadOnlySet<string> names, IdsRuleLists lists)
    {
        var template = new RuleTemplate(lists);
        var literal = new StringBuilder();
        for (var i = 0; i < text.Length; i++)
        {
            if (text[i] != '{')
            {
                literal.Append(text[i]);
                continue;
            }
            var close = text.IndexOf('}', i);
            if (close < 0) throw new IdsRuleException($"{path}: unclosed '{{' in \"{text}\"");
            if (literal.Length > 0)
            {
                template._parts.Add(literal.ToString());
                literal.Clear();
            }

            var body = text[(i + 1)..close];
            var pipe = body.IndexOf('|');
            var name = (pipe < 0 ? body : body[..pipe]).Trim();
            if (!names.Contains(name))
                throw new IdsRuleException($"{path}: unknown placeholder {{{name}}} (known: {string.Join(", ", names.Order())})");

            string? format = null, arg = null, arg2 = null;
            if (pipe >= 0)
            {
                var spec = body[(pipe + 1)..].Split(':');
                format = spec[0].Trim();
                arg = spec.Length > 1 ? spec[1] : null;
                arg2 = spec.Length > 2 ? spec[2] : null;
                if (!Formats.Contains(format))
                    throw new IdsRuleException($"{path}: unknown format |{format} (known: {string.Join(", ", Formats)})");
                if (format is "n" or "ports" && string.IsNullOrWhiteSpace(arg))
                    throw new IdsRuleException($"{path}: |{format} needs a noun, e.g. {{{name}|{format}:port}}");
                if (format == "map" && (arg == null || lists.Map(arg) == null))
                    throw new IdsRuleException($"{path}: |map needs the name of a map list, e.g. |map:riskyPorts");
            }
            template._parts.Add(new Placeholder(name, format, arg, arg2));
            i = close;
        }
        if (literal.Length > 0) template._parts.Add(literal.ToString());
        return template;
    }

    /// <param name="resolve">Value of a name: null, a string, a number or a list of strings.</param>
    public string Render(Func<string, object?> resolve)
    {
        var sb = new StringBuilder();
        foreach (var part in _parts)
        {
            if (part is string s) sb.Append(s);
            else if (part is Placeholder p) sb.Append(Format(resolve(p.Name), p));
        }
        return sb.ToString();
    }

    private string Format(object? value, Placeholder p)
    {
        switch (p.Format)
        {
            case null:
                return Text(value);
            case "bytes":
                return ToNumber(value) is double b ? FormatBytes((long)b) : "";
            case "rate":
                return ToNumber(value) is double r ? $"{FormatBytes((long)r)}/s" : "";
            case "n":
                var n = (long)(ToNumber(value) ?? (value is IReadOnlyList<string> l ? l.Count : 0));
                return p.Arg2 != null ? Plural(n, p.Arg!, p.Arg2) : Plural(n, p.Arg!);
            case "list":
                return value is IReadOnlyList<string> list
                    ? string.Join(", ", list.Take(3)) + (list.Count > 3 ? $" +{list.Count - 3}" : "")
                    : Text(value);
            case "ports":
                return Numbered(value, p.Arg!);
            case "paren":
                var inner = p.Arg != null ? Numbered(value, p.Arg) : Text(value);
                return inner.Length == 0 ? "" : $" ({inner})";
            case "hours":
                return ToNumber(value) is double secs ? $"{(int)(secs / 3600)}h" : "";
            case "map":
                var key = Text(value);
                return _lists.Map(p.Arg!)?.GetValueOrDefault(key) ?? key;
            case "colon":
                var c = Text(value);
                return c.Length == 0 ? "" : ":" + c;
            default:
                return Text(value);
        }
    }

    /// <summary>"port 22" or "ports 22, 80, 443, 445, 3389, …".</summary>
    private static string Numbered(object? value, string noun)
    {
        var items = value is IReadOnlyList<string> list ? list : Text(value) is { Length: > 0 } one ? [one] : [];
        if (items.Count == 0) return "";
        return items.Count == 1
            ? $"{noun} {items[0]}"
            : $"{noun}s {string.Join(", ", items.Take(5))}{(items.Count > 5 ? ", …" : "")}";
    }

    private static double? ToNumber(object? value) => value switch
    {
        double d => d,
        long l => l,
        int i => i,
        _ => null,
    };

    private static string Text(object? value) => value switch
    {
        null => "",
        string s => s,
        double d => d % 1 == 0 ? ((long)d).ToString(CultureInfo.InvariantCulture) : d.ToString("0.##", CultureInfo.InvariantCulture),
        long l => l.ToString(CultureInfo.InvariantCulture),
        int i => i.ToString(CultureInfo.InvariantCulture),
        IReadOnlyList<string> list => string.Join(", ", list),
        _ => value.ToString() ?? "",
    };
}
