using System.Reflection;
using MikrotikNetwork.Api.Services;
using MikrotikNetwork.Api.Services.Polling;

namespace MikrotikNetwork.Tests.Services;

public class RouterOsClientTests
{
    private static byte[] InvokeEncodeLength(int length)
    {
        var method = typeof(RouterOsClient).GetMethod("EncodeLength", BindingFlags.NonPublic | BindingFlags.Static)!;
        return (byte[])method.Invoke(null, [length])!;
    }

    private static string InvokeComputeMd5Hash(string password, string challenge)
    {
        var method = typeof(RouterOsClient).GetMethod("ComputeMd5Hash", BindingFlags.NonPublic | BindingFlags.Static)!;
        return (string)method.Invoke(null, [password, challenge])!;
    }

    [Theory]
    [InlineData(0, new byte[] { 0x00 })]
    [InlineData(1, new byte[] { 0x01 })]
    [InlineData(0x7F, new byte[] { 0x7F })]
    public void EncodeLength_OneByte(int length, byte[] expected)
    {
        var result = InvokeEncodeLength(length);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData(0x80, new byte[] { 0x80, 0x80 })]
    [InlineData(0xFF, new byte[] { 0x80, 0xFF })]
    [InlineData(0x3FFF, new byte[] { 0xBF, 0xFF })]
    public void EncodeLength_TwoBytes(int length, byte[] expected)
    {
        var result = InvokeEncodeLength(length);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData(0x4000, new byte[] { 0xC0, 0x40, 0x00 })]
    [InlineData(0x1FFFFF, new byte[] { 0xDF, 0xFF, 0xFF })]
    public void EncodeLength_ThreeBytes(int length, byte[] expected)
    {
        var result = InvokeEncodeLength(length);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData(0x200000, new byte[] { 0xE0, 0x20, 0x00, 0x00 })]
    [InlineData(0x0FFFFFFF, new byte[] { 0xEF, 0xFF, 0xFF, 0xFF })]
    public void EncodeLength_FourBytes(int length, byte[] expected)
    {
        var result = InvokeEncodeLength(length);
        Assert.Equal(expected, result);
    }

    [Fact]
    public void EncodeLength_FiveBytes()
    {
        var result = InvokeEncodeLength(0x10000000);
        Assert.Equal(5, result.Length);
        Assert.Equal(0xF0, result[0]);
    }

    [Fact]
    public void EncodeLength_Zero_SingleByte()
    {
        var result = InvokeEncodeLength(0);
        Assert.Single(result);
        Assert.Equal(0x00, result[0]);
    }

    [Fact]
    public void ComputeMd5Hash_ProducesValidHex()
    {
        var result = InvokeComputeMd5Hash("password", "0123456789abcdef");
        Assert.StartsWith("00", result);
        Assert.Equal(34, result.Length); // "00" + 32 hex characters
        Assert.Matches("^00[0-9a-f]{32}$", result);
    }

    [Fact]
    public void ComputeMd5Hash_DifferentPasswords_DifferentHashes()
    {
        var hash1 = InvokeComputeMd5Hash("pass1", "0123456789abcdef");
        var hash2 = InvokeComputeMd5Hash("pass2", "0123456789abcdef");
        Assert.NotEqual(hash1, hash2);
    }

    [Fact]
    public void ComputeMd5Hash_DifferentChallenges_DifferentHashes()
    {
        var hash1 = InvokeComputeMd5Hash("password", "0123456789abcdef");
        var hash2 = InvokeComputeMd5Hash("password", "fedcba9876543210");
        Assert.NotEqual(hash1, hash2);
    }

    [Fact]
    public void ComputeMd5Hash_EmptyPassword_Succeeds()
    {
        var result = InvokeComputeMd5Hash("", "0123456789abcdef");
        Assert.NotNull(result);
        Assert.Equal(34, result.Length);
    }

    [Theory]
    [InlineData(0)]
    [InlineData(1)]
    [InlineData(127)]
    [InlineData(128)]
    [InlineData(255)]
    [InlineData(16383)]
    [InlineData(16384)]
    [InlineData(2097151)]
    [InlineData(2097152)]
    public void EncodeLength_AllBoundaries_ProduceValidOutput(int length)
    {
        var result = InvokeEncodeLength(length);
        Assert.NotNull(result);
        Assert.InRange(result.Length, 1, 5);
    }

    [Fact]
    public void EncodeSentence_LengthPrefixedWordsAndTerminator()
    {
        var bytes = RouterOsClient.EncodeSentence(["/ip/address/print", "?dynamic=true"]);

        Assert.Equal([17, .. "/ip/address/print"u8.ToArray(), 13, .. "?dynamic=true"u8.ToArray(), 0], bytes);
    }

    /// <summary>Minimal fake router: answers every sentence with two !re rows and !done in a single write.</summary>
    private static async Task<(int Port, Func<List<List<string>>> Received, Task Server)> StartFakeRouterAsync(CancellationToken ct)
    {
        var listener = new System.Net.Sockets.TcpListener(System.Net.IPAddress.Loopback, 0);
        listener.Start();
        var port = ((System.Net.IPEndPoint)listener.LocalEndpoint).Port;
        var received = new List<List<string>>();
        var server = Task.Run(async () =>
        {
            using var socket = await listener.AcceptTcpClientAsync(ct);
            var stream = socket.GetStream();
            while (!ct.IsCancellationRequested)
            {
                var sentence = new List<string>();
                while (true)
                {
                    var len = stream.ReadByte();
                    if (len <= 0) break;
                    var buf = new byte[len];
                    await stream.ReadExactlyAsync(buf, ct);
                    sentence.Add(System.Text.Encoding.UTF8.GetString(buf));
                }
                if (sentence.Count == 0) return;
                lock (received) received.Add(sentence);
                var reply = RouterOsClient.EncodeSentence(["!re", "=address=10.0.0.1/24", "=interface=bridge"])
                    .Concat(RouterOsClient.EncodeSentence(["!re", "=address=192.168.1.1/24", "=interface=ether2"]))
                    .Concat(RouterOsClient.EncodeSentence(["!done"]))
                    .ToArray();
                await stream.WriteAsync(reply, ct);
            }
            listener.Stop();
        }, ct);
        await Task.Yield();
        return (port, () => { lock (received) return [.. received]; }, server);
    }

    [Fact]
    public async Task ExecuteCachedAsync_ParsesRows_AndAsksTheRouterOnceWithinMaxAge()
    {
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        var (port, received, _) = await StartFakeRouterAsync(cts.Token);
        using var client = await RouterOsClient.ConnectAsync("127.0.0.1", port, TimeSpan.FromSeconds(5), cts.Token);

        var first = await client.ExecuteCachedAsync("/ip/address/print", RouterOsReadAge.Config, cts.Token);
        var second = await client.ExecuteCachedAsync("/ip/address/print", RouterOsReadAge.Config, cts.Token);
        var route = await client.ExecuteCachedAsync("/ip/route/print", RouterOsReadAge.Config, cts.Token, "?dst-address=0.0.0.0/0");
        client.InvalidateCache();
        var afterInvalidate = await client.ExecuteCachedAsync("/ip/address/print", RouterOsReadAge.Config, cts.Token);

        Assert.Same(first, second);
        Assert.NotSame(first, afterInvalidate);
        Assert.Equal(["10.0.0.1/24", "192.168.1.1/24"], first.Select(r => r["address"]));
        Assert.Equal(2, route.Count);
        Assert.Equal([["/ip/address/print"], ["/ip/route/print", "?dst-address=0.0.0.0/0"], ["/ip/address/print"]], received());
    }
}
