using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Turns each poll's connected/disconnected state of the clients into ClientSession rows.
/// Polling only sees snapshots, so the raw state flickers: phones and IoT devices doze between
/// packets and miss a liveness probe now and then. A session therefore survives a short gap,
/// and a session ends when a different machine takes over a MAC (a shared docking station or
/// USB NIC), recognised by the DHCP host-name changing.
/// </summary>
public static class ClientSessionTracker
{
    /// <summary>A client back within this long continues its previous session instead of starting a new one.</summary>
    public static readonly TimeSpan ReconnectGrace = TimeSpan.FromMinutes(5);

    public enum Change { Connected, Disconnected, IdentityChanged }

    public sealed record Transition(Change Change, Client Client, string? PreviousHostname = null);

    /// <param name="clients">Every client this poll knows; ones not yet saved (Id 0) start their session next poll.</param>
    /// <param name="openSessions">The newest open session per client id.</param>
    /// <param name="lastClosedSessions">The newest closed session per client id, for clients that have no open one.</param>
    /// <param name="trafficOf">This poll's byte delta of a client, added to its session.</param>
    /// <param name="addSession">Persists a new session.</param>
    public static List<Transition> Apply(
        IEnumerable<Client> clients,
        IReadOnlyDictionary<long, ClientSession> openSessions,
        IReadOnlyDictionary<long, ClientSession> lastClosedSessions,
        Func<Client, (long TxBytes, long RxBytes)> trafficOf,
        Action<ClientSession> addSession,
        DateTime now)
    {
        var transitions = new List<Transition>();
        foreach (var client in clients)
        {
            if (client.Id == 0) continue;
            openSessions.TryGetValue(client.Id, out var session);

            if (client.IsConnected && session == null)
            {
                // A short drop of the same machine continues the session it left
                if (lastClosedSessions.TryGetValue(client.Id, out var previous)
                    && previous.DisconnectedAt is { } leftAt
                    && now - leftAt <= ReconnectGrace
                    && SameMachine(previous.Hostname, client.Hostname))
                {
                    previous.DisconnectedAt = null;
                    previous.Hostname ??= client.Hostname;
                    AddTraffic(previous, trafficOf(client));
                    continue;
                }
                addSession(Open(client, now));
                transitions.Add(new Transition(Change.Connected, client));
            }
            else if (client.IsConnected && session != null)
            {
                if (!SameMachine(session.Hostname, client.Hostname))
                {
                    // Another machine now holds this MAC: the old one's session ends here
                    session.DisconnectedAt = now;
                    var next = Open(client, now);
                    AddTraffic(next, trafficOf(client));
                    addSession(next);
                    transitions.Add(new Transition(Change.IdentityChanged, client, session.Hostname));
                    continue;
                }
                session.Hostname ??= client.Hostname;
                AddTraffic(session, trafficOf(client));
            }
            else if (!client.IsConnected && session != null)
            {
                // LastSeenAt is when the client was last confirmed, not when the grace period ran out
                session.DisconnectedAt = client.LastSeenAt > session.ConnectedAt ? client.LastSeenAt : session.ConnectedAt;
                transitions.Add(new Transition(Change.Disconnected, client));
            }
        }
        return transitions;
    }

    /// <summary>
    /// Sessions still open from before the service stopped would otherwise run straight through
    /// the downtime. Those whose client has not been seen for <paramref name="staleAfter"/> end
    /// when it was last seen; the next poll opens a fresh one if it is still there.
    /// </summary>
    public static int CloseStale(IEnumerable<(ClientSession Session, DateTime ClientLastSeenAt)> open, DateTime now, TimeSpan staleAfter)
    {
        var closed = 0;
        foreach (var (session, lastSeen) in open)
        {
            if (now - lastSeen <= staleAfter) continue;
            session.DisconnectedAt = lastSeen > session.ConnectedAt ? lastSeen : session.ConnectedAt;
            closed++;
        }
        return closed;
    }

    /// <summary>
    /// Whether two host-names name the same machine. An unknown name never counts as a change,
    /// and a domain suffix is ignored ("Aikos-PC" and "aikos-pc.home.lan" are one machine).
    /// </summary>
    public static bool SameMachine(string? a, string? b)
    {
        if (string.IsNullOrWhiteSpace(a) || string.IsNullOrWhiteSpace(b)) return true;
        return string.Equals(FirstLabel(a), FirstLabel(b), StringComparison.OrdinalIgnoreCase);

        static string FirstLabel(string name)
        {
            name = name.Trim();
            var dot = name.IndexOf('.');
            return dot > 0 ? name[..dot] : name;
        }
    }

    private static ClientSession Open(Client client, DateTime now) => new()
    {
        ClientId = client.Id,
        ConnectedAt = now,
        Hostname = client.Hostname,
        IpAddress = client.IpAddress,
        Interface = client.Interface,
        Signal = client.Signal,
        WifiChannel = client.WifiChannel,
    };

    private static void AddTraffic(ClientSession session, (long TxBytes, long RxBytes) delta)
    {
        session.TxBytes += delta.TxBytes;
        session.RxBytes += delta.RxBytes;
    }
}
