using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;
using static MikrotikNetwork.Api.Services.ClientSessionTracker;

namespace MikrotikNetwork.Tests.Services;

public class ClientSessionTrackerTests
{
    private static readonly DateTime Now = new(2026, 10, 23, 12, 0, 0, DateTimeKind.Utc);

    private static Client Client(bool connected, string? hostname = "laptop-a", int lastSeenSecondsAgo = 0) => new()
    {
        Id = 7,
        MacAddress = "DD:DD:DD:00:00:01",
        IpAddress = "192.168.40.50",
        Hostname = hostname,
        IsConnected = connected,
        LastSeenAt = Now.AddSeconds(-lastSeenSecondsAgo),
    };

    private static ClientSession Session(int connectedMinutesAgo, int? disconnectedSecondsAgo = null, string? hostname = "laptop-a") => new()
    {
        ClientId = 7,
        ConnectedAt = Now.AddMinutes(-connectedMinutesAgo),
        DisconnectedAt = disconnectedSecondsAgo is { } s ? Now.AddSeconds(-s) : null,
        Hostname = hostname,
    };

    private static (List<Transition> Transitions, List<ClientSession> Added) Run(
        Client client, ClientSession? open = null, ClientSession? lastClosed = null, (long, long) traffic = default)
    {
        var added = new List<ClientSession>();
        var transitions = Apply([client],
            open == null ? new Dictionary<long, ClientSession>() : new() { [7] = open },
            lastClosed == null ? new Dictionary<long, ClientSession>() : new() { [7] = lastClosed },
            _ => traffic, added.Add, Now);
        return (transitions, added);
    }

    [Fact]
    public void NewConnection_OpensSessionWithHostname()
    {
        var (transitions, added) = Run(Client(connected: true));

        var session = Assert.Single(added);
        Assert.Equal("laptop-a", session.Hostname);
        Assert.Equal(Now, session.ConnectedAt);
        Assert.Equal(Change.Connected, Assert.Single(transitions).Change);
    }

    [Fact]
    public void ShortDrop_ContinuesPreviousSession()
    {
        // A phone dozing through a liveness probe is back 20 s later
        var previous = Session(connectedMinutesAgo: 60, disconnectedSecondsAgo: 20);

        var (transitions, added) = Run(Client(connected: true), lastClosed: previous, traffic: (100, 200));

        Assert.Empty(added);
        Assert.Empty(transitions);
        Assert.Null(previous.DisconnectedAt);
        Assert.Equal(300, previous.TxBytes + previous.RxBytes);
    }

    [Fact]
    public void ReturnAfterGrace_StartsNewSession()
    {
        var previous = Session(connectedMinutesAgo: 60, disconnectedSecondsAgo: (int)ReconnectGrace.TotalSeconds + 1);

        var (_, added) = Run(Client(connected: true), lastClosed: previous);

        Assert.Single(added);
        Assert.NotNull(previous.DisconnectedAt);
    }

    [Fact]
    public void OtherMachineOnSameMac_DoesNotContinueSession()
    {
        // Laptop A left the docking station, laptop B was plugged in a minute later
        var previous = Session(connectedMinutesAgo: 60, disconnectedSecondsAgo: 60, hostname: "laptop-a");

        var (_, added) = Run(Client(connected: true, hostname: "laptop-b"), lastClosed: previous);

        Assert.Equal("laptop-b", Assert.Single(added).Hostname);
        Assert.NotNull(previous.DisconnectedAt);
    }

    [Fact]
    public void HostnameChangesWhileConnected_SplitsSession()
    {
        var open = Session(connectedMinutesAgo: 30, hostname: "laptop-a");

        var (transitions, added) = Run(Client(connected: true, hostname: "laptop-b"), open: open, traffic: (5, 5));

        Assert.Equal(Now, open.DisconnectedAt);
        var next = Assert.Single(added);
        Assert.Equal("laptop-b", next.Hostname);
        Assert.Equal(10, next.TxBytes + next.RxBytes);
        var t = Assert.Single(transitions);
        Assert.Equal(Change.IdentityChanged, t.Change);
        Assert.Equal("laptop-a", t.PreviousHostname);
    }

    [Theory]
    [InlineData("Aikos-PC", "aikos-pc.home.lan")]
    [InlineData("laptop-a", null)]
    [InlineData(null, "laptop-a")]
    public void SameMachine_IgnoresCaseDomainAndUnknownNames(string? a, string? b) =>
        Assert.True(SameMachine(a, b));

    [Fact]
    public void Disconnect_EndsAtLastSeen()
    {
        var open = Session(connectedMinutesAgo: 30);

        var (transitions, _) = Run(Client(connected: false, lastSeenSecondsAgo: 90), open: open);

        Assert.Equal(Now.AddSeconds(-90), open.DisconnectedAt);
        Assert.Equal(Change.Disconnected, Assert.Single(transitions).Change);
    }

    [Fact]
    public void UnsavedClient_IsSkipped()
    {
        var client = Client(connected: true);
        client.Id = 0;

        var (transitions, added) = Run(client);

        Assert.Empty(added);
        Assert.Empty(transitions);
    }

    [Fact]
    public void CloseStale_EndsSessionsAtLastSeen_KeepsRecentOnes()
    {
        var stale = Session(connectedMinutesAgo: 600);
        var fresh = Session(connectedMinutesAgo: 600);
        var lastSeenBeforeDowntime = Now.AddDays(-8);

        var closed = CloseStale([(stale, lastSeenBeforeDowntime), (fresh, Now.AddSeconds(-30))], Now, TimeSpan.FromMinutes(2));

        Assert.Equal(1, closed);
        Assert.Equal(stale.ConnectedAt, stale.DisconnectedAt); // last seen predates the session: never negative
        Assert.Null(fresh.DisconnectedAt);
    }
}
