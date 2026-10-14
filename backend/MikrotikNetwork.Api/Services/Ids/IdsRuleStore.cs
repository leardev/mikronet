using System.Text.Json;
using System.Text.Json.Nodes;

namespace MikrotikNetwork.Api.Services.Ids;

public sealed record IdsRuleFileStatus(
    string? Path,
    bool Exists,
    DateTime LoadedAt,
    DateTime? FileModifiedAt,
    string? Error,
    IReadOnlyList<string> CustomizedRules);

/// <summary>
/// Holds the active rule set: the built-in defaults merged with the optional override file at
/// Ids:RulesFile. <see cref="ReloadIfChanged"/> is cheap (one stat) and is called from the IDS
/// loop, so edits take effect within seconds. A file that fails to parse or validate is reported
/// through <see cref="Status"/> and the previous rules stay active.
/// </summary>
public sealed class IdsRuleStore
{
    private readonly string? _path;
    private readonly ILogger _logger;
    private readonly Lock _reloadLock = new();
    private volatile State _state;

    private sealed record State(IdsRuleSet Rules, JsonObject Effective, IdsRuleFileStatus Status, (bool Exists, DateTime Modified, long Length) Stamp);

    public IdsRuleStore(IConfiguration config, ILogger<IdsRuleStore> logger)
    {
        _path = config["Ids:RulesFile"] is { Length: > 0 } p ? System.IO.Path.GetFullPath(p) : null;
        _logger = logger;
        _state = DefaultState(_path);
        Reload();
    }

    private IdsRuleStore()
    {
        _logger = Microsoft.Extensions.Logging.Abstractions.NullLogger.Instance;
        _state = DefaultState(null);
    }

    /// <summary>Built-in rules only, no override file — for tests and tools.</summary>
    public static IdsRuleStore Defaults() => new();

    public IdsRuleSet Current => _state.Rules;

    public IdsRuleFileStatus Status => _state.Status;

    /// <summary>Defaults with the override applied, as the engine sees them; the starting point for editing the file.</summary>
    public string EffectiveJson => _state.Effective.ToJsonString(new JsonSerializerOptions { WriteIndented = true, Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping });

    private static State DefaultState(string? path) => new(
        IdsRuleSet.Default,
        IdsRuleSet.LoadDefaultJson(),
        new IdsRuleFileStatus(path, false, DateTime.UtcNow, null, null, []),
        (false, default, 0));

    /// <returns>True when the file changed and a reload was attempted.</returns>
    public bool ReloadIfChanged()
    {
        if (_path == null || Stamp() == _state.Stamp) return false;
        Reload();
        return true;
    }

    public IdsRuleFileStatus Reload()
    {
        lock (_reloadLock)
        {
            var stamp = Stamp();
            if (_path == null || !stamp.Exists)
            {
                if (_state.Stamp.Exists) _logger.LogInformation("IDS rules file {Path} is gone; using the built-in rules", _path);
                _state = DefaultState(_path) with { Stamp = stamp };
                return _state.Status;
            }

            try
            {
                var overlay = JsonNode.Parse(File.ReadAllText(_path), documentOptions: IdsRuleSet.ReadOptions) as JsonObject
                    ?? throw new IdsRuleException("the file must contain a JSON object");
                var merged = IdsRuleSet.Merge(IdsRuleSet.LoadDefaultJson(), overlay);
                var rules = IdsRuleSet.Parse(merged);
                var customized = (overlay["rules"] as JsonArray)?.OfType<JsonObject>()
                    .Select(r => r["id"]?.GetValue<string>()).OfType<string>().ToList() ?? [];
                _state = new State(rules, merged,
                    new IdsRuleFileStatus(_path, true, DateTime.UtcNow, stamp.Modified, null, customized), stamp);
                _logger.LogInformation("Loaded IDS rules from {Path} ({Customized} customised, {Total} total)",
                    _path, customized.Count, rules.Rules.Count);
            }
            catch (Exception ex) when (ex is JsonException or IdsRuleException or IOException or UnauthorizedAccessException or InvalidOperationException)
            {
                var message = ex is JsonException json
                    ? $"Invalid JSON{(json.LineNumber is long line ? $" at line {line + 1}" : "")}: {json.Message}"
                    : ex.Message;
                // Keep the rules that were working; a half-edited file must not switch the IDS off
                _state = _state with
                {
                    Status = _state.Status with { Path = _path, Exists = true, FileModifiedAt = stamp.Modified, Error = message },
                    Stamp = stamp,
                };
                _logger.LogWarning("IDS rules file {Path} was not loaded, keeping the previous rules: {Error}", _path, message);
            }
            return _state.Status;
        }
    }

    private (bool Exists, DateTime Modified, long Length) Stamp()
    {
        if (_path == null) return (false, default, 0);
        try
        {
            var info = new FileInfo(_path);
            return info.Exists ? (true, info.LastWriteTimeUtc, info.Length) : (false, default, 0);
        }
        catch (IOException)
        {
            return (false, default, 0);
        }
    }
}
