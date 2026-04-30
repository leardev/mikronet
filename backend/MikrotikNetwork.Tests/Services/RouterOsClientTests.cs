using System.Reflection;
using MikrotikNetwork.Api.Services;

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
}
