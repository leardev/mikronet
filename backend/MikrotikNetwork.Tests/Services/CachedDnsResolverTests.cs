using System.Net;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

// The cache is process-wide, so these use names no other test resolves
public class CachedDnsResolverTests
{
    [Fact]
    public async Task RepeatedLookups_HitTheResolverOnce()
    {
        var calls = 0;
        Task<IPAddress[]> Lookup(string _, CancellationToken __) { calls++; return Task.FromResult(new[] { IPAddress.Parse("157.240.0.35") }); }

        var first = await CachedDnsResolver.ResolveAsync("cache-hit.test", lookup: Lookup);
        var second = await CachedDnsResolver.ResolveAsync("CACHE-HIT.test", lookup: Lookup);

        Assert.Equal(1, calls);
        Assert.Equal(first, second);
    }

    [Fact]
    public async Task FailedOrEmptyAnswers_AreNotCached()
    {
        var calls = 0;
        Task<IPAddress[]> Empty(string _, CancellationToken __) { calls++; return Task.FromResult(Array.Empty<IPAddress>()); }

        Assert.Empty(await CachedDnsResolver.ResolveAsync("empty-answer.test", lookup: Empty));
        Assert.Empty(await CachedDnsResolver.ResolveAsync("empty-answer.test", lookup: Empty));
        Assert.Equal(2, calls);

        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            CachedDnsResolver.ResolveAsync("throws.test", lookup: (_, _) => throw new InvalidOperationException()));
        var recovered = await CachedDnsResolver.ResolveAsync("throws.test", lookup: (_, _) => Task.FromResult(new[] { IPAddress.Loopback }));
        Assert.Equal([IPAddress.Loopback], recovered);
    }

    [Fact]
    public async Task Answers_ExpireAfterTheTtl()
    {
        var time = new ManualTime(new DateTimeOffset(2026, 10, 13, 12, 0, 0, TimeSpan.Zero));
        var calls = 0;
        Task<IPAddress[]> Lookup(string _, CancellationToken __) { calls++; return Task.FromResult(new[] { IPAddress.Parse($"10.0.0.{calls}") }); }

        await CachedDnsResolver.ResolveAsync("expiry.test", lookup: Lookup, time: time);
        time.Advance(CachedDnsResolver.Ttl - TimeSpan.FromSeconds(1));
        var stillCached = await CachedDnsResolver.ResolveAsync("expiry.test", lookup: Lookup, time: time);
        time.Advance(TimeSpan.FromSeconds(2));
        var refreshed = await CachedDnsResolver.ResolveAsync("expiry.test", lookup: Lookup, time: time);

        Assert.Equal([IPAddress.Parse("10.0.0.1")], stillCached);
        Assert.Equal([IPAddress.Parse("10.0.0.2")], refreshed);
        Assert.Equal(2, calls);
    }

    [Fact]
    public async Task CallersCannotCorruptTheCachedAnswer()
    {
        Task<IPAddress[]> Lookup(string _, CancellationToken __) =>
            Task.FromResult(new[] { IPAddress.Parse("192.0.2.1"), IPAddress.Parse("192.0.2.2") });

        var first = await CachedDnsResolver.ResolveAsync("mutation.test", lookup: Lookup);
        first[0] = IPAddress.Parse("203.0.113.66");
        var second = await CachedDnsResolver.ResolveAsync("mutation.test", lookup: Lookup);
        second[1] = IPAddress.Parse("203.0.113.77");
        var third = await CachedDnsResolver.ResolveAsync("mutation.test", lookup: Lookup);

        Assert.Equal([IPAddress.Parse("192.0.2.1"), IPAddress.Parse("192.0.2.2")], third);
    }

    private sealed class ManualTime(DateTimeOffset start) : TimeProvider
    {
        private DateTimeOffset _now = start;
        public void Advance(TimeSpan by) => _now += by;
        public override DateTimeOffset GetUtcNow() => _now;
    }

    [Fact]
    public async Task IpLiterals_SkipTheResolver()
    {
        var result = await CachedDnsResolver.ResolveAsync("2001:db8::1", lookup: (_, _) => throw new InvalidOperationException("must not resolve"));
        Assert.Equal([IPAddress.Parse("2001:db8::1")], result);
    }
}
