using System.Text;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Renders the difference between two watchdog values as an aligned +/- block so notification
/// channels can show which records actually changed instead of two opaque strings.
/// </summary>
public static class WatchdogValueDiff
{
    public readonly record struct DnsRecord(string Family, string Address);

    /// <summary>Parses the canonical watchdog DNS value, e.g. "A: 1.2.3.4, 5.6.7.8 | AAAA: ::1".</summary>
    public static List<DnsRecord> ParseDns(string? value)
    {
        var records = new List<DnsRecord>();
        if (string.IsNullOrWhiteSpace(value)) return records;

        foreach (var part in value.Split('|', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries))
        {
            // IPv6 addresses contain colons, so only the "A: " / "AAAA: " prefix separator counts.
            var sep = part.IndexOf(": ", StringComparison.Ordinal);
            if (sep < 0)
            {
                records.Add(new DnsRecord(string.Empty, part));
                continue;
            }

            var family = part[..sep].Trim();
            foreach (var address in part[(sep + 2)..].Split(',', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries))
                records.Add(new DnsRecord(family, address));
        }

        return records;
    }

    public static string Render(WatchdogCheckType checkType, string? previous, string? current)
    {
        if (checkType != WatchdogCheckType.Dns) return RenderPlain(previous, current);

        var before = ParseDns(previous);
        var after = ParseDns(current);
        if (before.Count == 0 && after.Count == 0) return RenderPlain(previous, current);

        var removed = before.Except(after).ToList();
        var added = after.Except(before).ToList();
        var unchanged = after.Intersect(before).ToList();

        var width = before.Concat(after).Max(r => r.Family.Length);
        var sb = new StringBuilder();
        foreach (var r in removed) AppendRow(sb, '-', r, width);
        foreach (var r in added) AppendRow(sb, '+', r, width);
        foreach (var r in unchanged) AppendRow(sb, ' ', r, width);

        return sb.ToString().TrimEnd('\n');
    }

    private static void AppendRow(StringBuilder sb, char marker, DnsRecord record, int familyWidth)
    {
        sb.Append(marker).Append(' ').Append(record.Family.PadRight(familyWidth)).Append("  ").Append(record.Address).Append('\n');
    }

    private static string RenderPlain(string? previous, string? current)
    {
        var lines = new List<string>();
        if (!string.IsNullOrWhiteSpace(previous)) lines.Add($"- {previous}");
        if (!string.IsNullOrWhiteSpace(current)) lines.Add($"+ {current}");
        return string.Join('\n', lines);
    }
}
