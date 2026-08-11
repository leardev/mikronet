using System.Diagnostics;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

/// <summary>
/// The classifier runs for every connection of every poll cycle on routers with tens of thousands
/// of tracked connections, so these tests pin down its throughput.
/// </summary>
public class ApplicationClassifierPerformanceTests : IClassFixture<ApplicationClassifierTests.SignaturesFixture>
{
    public ApplicationClassifierPerformanceTests(ApplicationClassifierTests.SignaturesFixture _) { }

    private static readonly string[] Hosts =
    [
        "ipv4-c001.fra001.ix.nflxvideo.net",
        "rr1---sn-4g5e6nez.googlevideo.com",
        "instagram.fbre2-2.fna.fbcdn.net",
        "video.twimg.com.cdn.cloudflare.net",
        "steamcdn-a.akamaihd.net",
        "courier.push.apple.com",
        "some-host.example.org",
        "a23-45-67-89.deploy.static.akamaitechnologies.com",
    ];

    private static readonly (string Name, string Domain)[] Asns =
    [
        ("NETFLIX-ASN", "netflix.com"),
        ("GOOGLE LLC", "google.com"),
        ("FACEBOOK, INC.", "facebook.com"),
        ("CLOUDFLARENET", "cloudflare.com"),
        ("AKAMAI-AS", "akamai.com"),
        ("APPLE-ENGINEERING", "apple.com"),
        ("SOME LOCAL ISP AG", "some-isp.example"),
    ];

    private static readonly (string Proto, int Port)[] Ports =
    [
        ("TCP", 443), ("UDP", 443), ("TCP", 80), ("TCP", 22), ("UDP", 53),
        ("TCP", 5223), ("TCP", 40800), ("UDP", 27015), ("TCP", 8006), ("TCP", 993),
    ];

    /// <summary>
    /// Every call is a distinct input, so the result cache never helps. A single timed pass is
    /// prone to flaking from transient scheduler/GC noise on shared CI runners, so this takes the
    /// best of several timed trials (each trial uses a fresh set of inputs so the cache stays cold).
    /// </summary>
    [Fact]
    public void Classify_ColdCache_HandlesHighVolume()
    {
        const int iterations = 100_000;
        const int trials = 5;

        // Warm up the JIT without seeding the cache for the measured inputs
        for (var i = 0; i < 1000; i++)
            ApplicationClassifier.Classify("TCP", 443, "WARMUP", "warmup.example", $"warmup-{i}.example.com");

        var bestPerCall = double.MaxValue;
        for (var trial = 0; trial < trials; trial++)
        {
            var sw = Stopwatch.StartNew();
            for (var i = 0; i < iterations; i++)
            {
                var (proto, port) = Ports[i % Ports.Length];
                var (asName, asDomain) = Asns[i % Asns.Length];
                var host = $"t{trial}-n{i}.{Hosts[i % Hosts.Length]}";
                ApplicationClassifier.Classify(proto, port, asName, asDomain, host);
            }
            sw.Stop();

            var perCall = sw.Elapsed.TotalMicroseconds / iterations;
            if (perCall < bestPerCall) bestPerCall = perCall;
        }

        Assert.True(bestPerCall < 25,
            $"Best of {trials} trials still took {bestPerCall:F2}µs per connection for {iterations} connections");
    }

    /// <summary>Repeated connections to the same destination must be served from the cache.</summary>
    [Fact]
    public void Classify_WarmCache_IsNearlyFree()
    {
        const int iterations = 200_000;
        ApplicationClassifier.Classify("TCP", 443, "NETFLIX-ASN", "netflix.com", "ipv4-c001.fra001.ix.nflxvideo.net");

        var sw = Stopwatch.StartNew();
        for (var i = 0; i < iterations; i++)
            ApplicationClassifier.Classify("TCP", 443, "NETFLIX-ASN", "netflix.com", "ipv4-c001.fra001.ix.nflxvideo.net");
        sw.Stop();

        var perCall = sw.Elapsed.TotalMicroseconds / iterations;
        Assert.True(perCall < 2,
            $"Cached classification took {perCall:F2}µs per connection ({sw.ElapsedMilliseconds}ms for {iterations})");
    }

    [Fact]
    public void Classify_IsThreadSafe()
    {
        var results = new string[8][];
        Parallel.For(0, 8, t =>
        {
            var local = new string[500];
            for (var i = 0; i < local.Length; i++)
            {
                var (proto, port) = Ports[i % Ports.Length];
                var (asName, asDomain) = Asns[i % Asns.Length];
                local[i] = ApplicationClassifier.Classify(proto, port, asName, asDomain, Hosts[i % Hosts.Length]);
            }
            results[t] = local;
        });

        for (var t = 1; t < results.Length; t++)
            Assert.Equal(results[0], results[t]);
    }
}
