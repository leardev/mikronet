using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Minimal RouterOS API client implementing the word-length protocol.
/// Supports plaintext login (post-6.43 method) and command execution.
/// </summary>
public sealed class RouterOsClient : IDisposable
{
    // Per-command read/write timeout. NetworkStream.ReadAsync does NOT respect
    // Socket.ReceiveTimeout (that only applies to synchronous reads), so we must
    // enforce timeouts via CancellationToken to avoid infinite hangs when the
    // RouterOS API stream gets desynced (e.g. after a malformed !trap response).
    private static readonly TimeSpan CommandTimeout = TimeSpan.FromSeconds(30);

    private readonly TcpClient _tcp;
    private readonly NetworkStream _stream;

    private RouterOsClient(TcpClient tcp)
    {
        _tcp = tcp;
        _stream = tcp.GetStream();
    }

    public static async Task<RouterOsClient> ConnectAsync(string host, int port, TimeSpan timeout, CancellationToken ct)
    {
        var tcp = new TcpClient();
        using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(timeout);
        await tcp.ConnectAsync(host, port, cts.Token);
        tcp.ReceiveTimeout = (int)timeout.TotalMilliseconds;
        tcp.SendTimeout = (int)timeout.TotalMilliseconds;

        // Enable TCP keepalive to prevent cloud NAT/firewall idle timeouts
        // from silently dropping long-lived streaming connections (e.g. /log/listen)
        tcp.Client.SetSocketOption(SocketOptionLevel.Socket, SocketOptionName.KeepAlive, true);
        tcp.Client.SetSocketOption(SocketOptionLevel.Tcp, SocketOptionName.TcpKeepAliveTime, 60);
        tcp.Client.SetSocketOption(SocketOptionLevel.Tcp, SocketOptionName.TcpKeepAliveInterval, 15);
        tcp.Client.SetSocketOption(SocketOptionLevel.Tcp, SocketOptionName.TcpKeepAliveRetryCount, 4);

        return new RouterOsClient(tcp);
    }

    /// <summary>
    /// Clear socket timeouts for long-lived streaming connections where
    /// no data may arrive for extended periods (e.g. /log/listen).
    /// </summary>
    public void ClearSocketTimeouts()
    {
        _tcp.ReceiveTimeout = 0;
        _tcp.SendTimeout = 0;
    }

    public async Task LoginAsync(string username, string password, CancellationToken ct)
    {
        // Post-6.43 plaintext login
        await SendWordAsync("/login", ct);
        await SendWordAsync($"=name={username}", ct);
        await SendWordAsync($"=password={password}", ct);
        await SendWordAsync("", ct); // end of sentence

        var response = await ReadSentenceAsync(ct);

        if (response.Count == 0)
            throw new InvalidOperationException("Empty login response");

        // Check for challenge-based login (pre-6.43)
        var retWord = response.FirstOrDefault(w => w.StartsWith("=ret="));
        if (retWord != null)
        {
            var challenge = retWord[5..];
            var hash = ComputeMd5Hash(password, challenge);

            await SendWordAsync("/login", ct);
            await SendWordAsync($"=name={username}", ct);
            await SendWordAsync($"=response={hash}", ct);
            await SendWordAsync("", ct);

            response = await ReadSentenceAsync(ct);
        }

        if (response.Any(w => w.StartsWith("!trap")))
        {
            var msg = response.FirstOrDefault(w => w.StartsWith("=message="));
            throw new InvalidOperationException($"Login failed: {msg?[9..] ?? "unknown error"}");
        }
    }


    public async Task<List<Dictionary<string, string>>> ExecuteAsync(string command, CancellationToken ct)
    {
        using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(CommandTimeout);
        var token = cts.Token;
        await SendWordAsync(command, token);
        await SendWordAsync("", token);
        return await ReadResponseAsync(token);
    }

    /// <summary>Execute a command with additional parameter words, e.g. for /ping address=X count=1.</summary>
    public async Task<List<Dictionary<string, string>>> ExecuteAsync(string command, IEnumerable<(string Key, string Value)> args, CancellationToken ct)
    {
        using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(CommandTimeout);
        var token = cts.Token;
        await SendWordAsync(command, token);
        foreach (var (k, v) in args)
            await SendWordAsync($"={k}={v}", token);
        await SendWordAsync("", token);
        return await ReadResponseAsync(token);
    }

    /// <summary>Execute a command with raw API words, e.g. "?dynamic=true" queries or "=.proplist=a,b".</summary>
    public async Task<List<Dictionary<string, string>>> ExecuteWordsAsync(string command, IEnumerable<string> words, CancellationToken ct)
    {
        using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(CommandTimeout);
        var token = cts.Token;
        await SendWordAsync(command, token);
        foreach (var word in words)
            await SendWordAsync(word, token);
        await SendWordAsync("", token);
        return await ReadResponseAsync(token);
    }

    private async Task<List<Dictionary<string, string>>> ReadResponseAsync(CancellationToken ct)
    {
        var results = new List<Dictionary<string, string>>();
        var current = new Dictionary<string, string>();

        while (true)
        {
            var sentence = await ReadSentenceAsync(ct);
            if (sentence.Count == 0) continue;

            if (sentence[0] == "!re")
            {
                current = [];
                foreach (var word in sentence.Skip(1))
                {
                    if (word.StartsWith('='))
                    {
                        var eqIdx = word.IndexOf('=', 1);
                        if (eqIdx > 0)
                        {
                            var key = word[1..eqIdx];
                            var val = word[(eqIdx + 1)..];
                            current[key] = val;
                        }
                    }
                }
                results.Add(current);
            }
            else if (sentence[0] == "!done")
            {
                // Also capture attributes from !done (e.g., single-result commands)
                if (sentence.Count > 1 && results.Count == 0)
                {
                    current = [];
                    foreach (var word in sentence.Skip(1))
                    {
                        if (word.StartsWith('='))
                        {
                            var eqIdx = word.IndexOf('=', 1);
                            if (eqIdx > 0)
                            {
                                current[word[1..eqIdx]] = word[(eqIdx + 1)..];
                            }
                        }
                    }
                    if (current.Count > 0) results.Add(current);
                }
                break;
            }
            else if (sentence[0] == "!trap")
            {
                var msg = sentence.FirstOrDefault(w => w.StartsWith("=message="));
                // RouterOS always follows !trap with !done — drain it to keep the stream in sync.
                // If we throw immediately, the orphaned !done stays in the buffer and corrupts
                // the next command's response (stream desyncs, causing DNS replies to appear
                // as connection tracking entries, etc.).
                try
                {
                    while (true)
                    {
                        var drain = await ReadSentenceAsync(ct);
                        if (drain.Count > 0 && drain[0] == "!done") break;
                    }
                }
                catch { /* best-effort drain */ }
                throw new InvalidOperationException($"Command error: {msg?[9..] ?? "unknown"}");
            }
            else if (sentence[0] == "!fatal")
            {
                throw new InvalidOperationException($"Fatal error: {string.Join(' ', sentence.Skip(1))}");
            }
        }

        return results;
    }

    public async Task<Dictionary<string, string>?> ExecuteSingleAsync(string command, CancellationToken ct)
    {
        var results = await ExecuteAsync(command, ct);
        return results.FirstOrDefault();
    }

    /// <summary>
    /// Subscribe to a RouterOS /listen or streaming command.
    /// Yields each !re sentence as a dictionary until the CancellationToken is cancelled.
    /// The caller MUST cancel the token to stop listening (RouterOS listen commands never send !done).
    /// </summary>
    public async IAsyncEnumerable<Dictionary<string, string>> SubscribeAsync(
        string command,
        [System.Runtime.CompilerServices.EnumeratorCancellation] CancellationToken ct)
    {
        await SendWordAsync(command, ct);
        await SendWordAsync("", ct); // end of sentence

        while (!ct.IsCancellationRequested)
        {
            List<string> sentence;
            try
            {
                sentence = await ReadSentenceAsync(ct);
            }
            catch (OperationCanceledException)
            {
                yield break;
            }
            catch (IOException)
            {
                yield break;
            }

            if (sentence.Count == 0) continue;

            if (sentence[0] == "!re")
            {
                var dict = new Dictionary<string, string>();
                foreach (var word in sentence.Skip(1))
                {
                    if (word.StartsWith('='))
                    {
                        var eqIdx = word.IndexOf('=', 1);
                        if (eqIdx > 0)
                            dict[word[1..eqIdx]] = word[(eqIdx + 1)..];
                    }
                }
                yield return dict;
            }
            else if (sentence[0] == "!done" || sentence[0] == "!fatal")
            {
                yield break;
            }
            else if (sentence[0] == "!trap")
            {
                // Drain following !done and stop
                try { await ReadSentenceAsync(ct); } catch { /* best-effort */ }
                yield break;
            }
        }
    }

    // --- Protocol implementation ---

    private async Task SendWordAsync(string word, CancellationToken ct)
    {
        var bytes = Encoding.UTF8.GetBytes(word);
        var lenBytes = EncodeLength(bytes.Length);
        await _stream.WriteAsync(lenBytes, ct);
        if (bytes.Length > 0)
            await _stream.WriteAsync(bytes, ct);
    }

    private async Task<List<string>> ReadSentenceAsync(CancellationToken ct)
    {
        var sentence = new List<string>();
        while (true)
        {
            var word = await ReadWordAsync(ct);
            if (word.Length == 0) break; // end of sentence
            sentence.Add(word);
        }
        return sentence;
    }

    private async Task<string> ReadWordAsync(CancellationToken ct)
    {
        var len = await ReadLengthAsync(ct);
        if (len == 0) return "";

        var buf = new byte[len];
        var read = 0;
        while (read < len)
        {
            var n = await _stream.ReadAsync(buf.AsMemory(read, (int)(len - read)), ct);
            if (n == 0) throw new IOException("Connection closed");
            read += n;
        }
        return Encoding.UTF8.GetString(buf);
    }

    private async Task<long> ReadLengthAsync(CancellationToken ct)
    {
        var first = await ReadByteAsync(ct);

        if ((first & 0x80) == 0)
            return first;

        if ((first & 0xC0) == 0x80)
        {
            var second = await ReadByteAsync(ct);
            return ((first & 0x3F) << 8) | second;
        }

        if ((first & 0xE0) == 0xC0)
        {
            var b2 = await ReadByteAsync(ct);
            var b3 = await ReadByteAsync(ct);
            return ((first & 0x1F) << 16) | (b2 << 8) | b3;
        }

        if ((first & 0xF0) == 0xE0)
        {
            var b2 = await ReadByteAsync(ct);
            var b3 = await ReadByteAsync(ct);
            var b4 = await ReadByteAsync(ct);
            return ((first & 0x0F) << 24) | (b2 << 16) | (b3 << 8) | b4;
        }

        // 5-byte length
        var bb2 = await ReadByteAsync(ct);
        var bb3 = await ReadByteAsync(ct);
        var bb4 = await ReadByteAsync(ct);
        var bb5 = await ReadByteAsync(ct);
        return ((long)bb2 << 24) | ((long)bb3 << 16) | ((long)bb4 << 8) | bb5;
    }

    private async Task<byte> ReadByteAsync(CancellationToken ct)
    {
        var buf = new byte[1];
        var n = await _stream.ReadAsync(buf, ct);
        if (n == 0) throw new IOException("Connection closed");
        return buf[0];
    }

    private static byte[] EncodeLength(int length)
    {
        if (length < 0x80)
            return [(byte)length];
        if (length < 0x4000)
            return [(byte)((length >> 8) | 0x80), (byte)(length & 0xFF)];
        if (length < 0x200000)
            return [(byte)((length >> 16) | 0xC0), (byte)((length >> 8) & 0xFF), (byte)(length & 0xFF)];
        if (length < 0x10000000)
            return [(byte)((length >> 24) | 0xE0), (byte)((length >> 16) & 0xFF), (byte)((length >> 8) & 0xFF), (byte)(length & 0xFF)];
        return [0xF0, (byte)((length >> 24) & 0xFF), (byte)((length >> 16) & 0xFF), (byte)((length >> 8) & 0xFF), (byte)(length & 0xFF)];
    }

    private static string ComputeMd5Hash(string password, string challenge)
    {
        var challengeBytes = Convert.FromHexString(challenge);
        var passBytes = Encoding.UTF8.GetBytes(password);
        var buf = new byte[1 + passBytes.Length + challengeBytes.Length];
        buf[0] = 0;
        passBytes.CopyTo(buf, 1);
        challengeBytes.CopyTo(buf, 1 + passBytes.Length);
        var hash = MD5.HashData(buf);
        return "00" + Convert.ToHexString(hash).ToLowerInvariant();
    }

    public void Dispose()
    {
        _stream.Dispose();
        _tcp.Dispose();
    }
}
