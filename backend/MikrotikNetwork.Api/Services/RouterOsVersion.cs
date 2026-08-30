using System.Text.RegularExpressions;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Helpers for parsing and comparing RouterOS version strings.
/// Supports formats like "7.22.3", "7.23rc2", "7.23beta1", "6.49.10".
/// </summary>
public static partial class RouterOsVersion
{
    [GeneratedRegex(@"^(\d+)\.(\d+)(?:\.(\d+))?(?:(?:rc|beta|alpha)(\d*))?", RegexOptions.IgnoreCase)]
    private static partial Regex VersionPattern();

    /// <summary>
    /// Parses a RouterOS version string into comparable components.
    /// "7.22.3" → (7, 22, 3, int.MaxValue)  (stable: pre-release rank is highest)
    /// "7.23rc2" → (7, 23, 0, 2)
    /// Returns null if the version can't be parsed.
    /// </summary>
    public static (int Major, int Minor, int Patch, int PreRelease)? Parse(string version)
    {
        var m = VersionPattern().Match(version);
        if (!m.Success) return null;

        var major = int.Parse(m.Groups[1].Value);
        var minor = int.Parse(m.Groups[2].Value);
        var patch = m.Groups[3].Success ? int.Parse(m.Groups[3].Value) : 0;
        // Pre-release versions (rc/beta/alpha) sort below the same base version.
        // Stable releases get int.MaxValue so they always rank above pre-releases.
        var preRelease = m.Groups[4].Success || version.Contains("rc", StringComparison.OrdinalIgnoreCase)
                       || version.Contains("beta", StringComparison.OrdinalIgnoreCase)
                       || version.Contains("alpha", StringComparison.OrdinalIgnoreCase)
            ? (m.Groups[4].Success && m.Groups[4].Value.Length > 0 ? int.Parse(m.Groups[4].Value) : 0)
            : int.MaxValue;

        return (major, minor, patch, preRelease);
    }

    /// <summary>
    /// Compares two RouterOS version strings.
    /// Returns &gt;0 if a is newer, &lt;0 if b is newer, 0 if equal.
    /// Unparseable versions sort below everything.
    /// </summary>
    public static int Compare(string a, string b)
    {
        var pa = Parse(a);
        var pb = Parse(b);
        if (pa is null && pb is null) return 0;
        if (pa is null) return -1;
        if (pb is null) return 1;

        var va = pa.Value;
        var vb = pb.Value;
        int cmp;
        if ((cmp = va.Major.CompareTo(vb.Major)) != 0) return cmp;
        if ((cmp = va.Minor.CompareTo(vb.Minor)) != 0) return cmp;
        if ((cmp = va.Patch.CompareTo(vb.Patch)) != 0) return cmp;
        return va.PreRelease.CompareTo(vb.PreRelease);
    }

    /// <summary>
    /// Returns the newest of the given version strings, or null when the sequence is empty.
    /// </summary>
    public static string? Latest(IEnumerable<string> versions)
    {
        string? best = null;
        foreach (var v in versions)
        {
            if (best is null || Compare(v, best) > 0) best = v;
        }
        return best;
    }

    /// <summary>
    /// Returns true if version <paramref name="installed"/> is outdated relative to
    /// <paramref name="latestStable"/> and <paramref name="latestLts"/>.
    /// A device is outdated unless:
    ///   - Its version >= latestStable, OR
    ///   - It's on the LTS branch (same major.minor) and >= latestLts.
    /// Pre-release versions (rc/beta/alpha) of the current stable are considered outdated.
    /// </summary>
    public static bool IsOutdated(string installed, string? latestStable, string? latestLts)
    {
        if (latestStable is null && latestLts is null) return false;

        // If installed >= latestStable → not outdated
        if (latestStable is not null && Compare(installed, latestStable) >= 0) return false;

        // If installed is on the LTS branch (same major.minor) and >= latestLts → not outdated
        if (latestLts is not null)
        {
            var installedParsed = Parse(installed);
            var ltsParsed = Parse(latestLts);
            if (installedParsed is not null && ltsParsed is not null &&
                installedParsed.Value.Major == ltsParsed.Value.Major &&
                installedParsed.Value.Minor == ltsParsed.Value.Minor &&
                Compare(installed, latestLts) >= 0)
            {
                return false;
            }
        }

        return true;
    }
}
