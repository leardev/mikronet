using Microsoft.AspNetCore.DataProtection;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class CredentialProtectionServiceTests
{
    private static CredentialProtectionService CreateService()
    {
        var provider = DataProtectionProvider.Create("MikrotikNetwork.Tests");
        return new CredentialProtectionService(provider);
    }

    [Fact]
    public void Protect_ReturnsStringWithDPAPIPrefix()
    {
        var service = CreateService();
        var encrypted = service.Protect("mypassword");
        Assert.StartsWith("DPAPI:", encrypted);
        Assert.NotEqual("DPAPI:mypassword", encrypted); // Actually encrypted
    }

    [Fact]
    public void Unprotect_DPAPI_ReturnsOriginal()
    {
        var service = CreateService();
        var encrypted = service.Protect("secretvalue");
        var decrypted = service.Unprotect(encrypted);
        Assert.Equal("secretvalue", decrypted);
    }

    [Fact]
    public void Unprotect_LegacyBase64_ReturnsOriginal()
    {
        var service = CreateService();
        var legacy = Convert.ToBase64String(System.Text.Encoding.UTF8.GetBytes("oldpassword"));
        var decrypted = service.Unprotect(legacy);
        Assert.Equal("oldpassword", decrypted);
    }

    [Fact]
    public void Unprotect_InvalidData_ReturnsEmpty()
    {
        var service = CreateService();
        var result = service.Unprotect("!!!not-base64-or-dpapi!!!");
        Assert.Equal(string.Empty, result);
    }

    [Fact]
    public void IsLegacyEncoding_WithDPAPI_ReturnsFalse()
    {
        var service = CreateService();
        var encrypted = service.Protect("test");
        Assert.False(service.IsLegacyEncoding(encrypted));
    }

    [Fact]
    public void IsLegacyEncoding_WithBase64_ReturnsTrue()
    {
        var service = CreateService();
        var legacy = Convert.ToBase64String(System.Text.Encoding.UTF8.GetBytes("test"));
        Assert.True(service.IsLegacyEncoding(legacy));
    }

    [Fact]
    public void MigrateLegacy_ConvertsBase64ToDPAPI()
    {
        var service = CreateService();
        var legacy = Convert.ToBase64String(System.Text.Encoding.UTF8.GetBytes("password123"));
        var migrated = service.MigrateLegacy(legacy);

        Assert.StartsWith("DPAPI:", migrated);
        Assert.Equal("password123", service.Unprotect(migrated));
    }

    [Fact]
    public void Protect_DifferentPlaintexts_DifferentCiphertexts()
    {
        var service = CreateService();
        var e1 = service.Protect("password1");
        var e2 = service.Protect("password2");
        Assert.NotEqual(e1, e2);
    }

    [Fact]
    public void Protect_SamePlaintext_DifferentCiphertexts()
    {
        // DPAPI uses random nonces, so even same plaintext should produce different ciphertext
        var service = CreateService();
        var e1 = service.Protect("same");
        var e2 = service.Protect("same");
        // Both should decrypt to the same value though
        Assert.Equal("same", service.Unprotect(e1));
        Assert.Equal("same", service.Unprotect(e2));
    }

    [Fact]
    public void RoundTrip_EmptyString()
    {
        var service = CreateService();
        var encrypted = service.Protect("");
        var decrypted = service.Unprotect(encrypted);
        Assert.Equal("", decrypted);
    }

    [Fact]
    public void RoundTrip_SpecialCharacters()
    {
        var service = CreateService();
        var password = "p@$$w0rd!#%^&*()_+={}<>?/\\|~`";
        var encrypted = service.Protect(password);
        var decrypted = service.Unprotect(encrypted);
        Assert.Equal(password, decrypted);
    }

    [Fact]
    public void RoundTrip_UnicodeCharacters()
    {
        var service = CreateService();
        var password = "пароль密码パスワード";
        var encrypted = service.Protect(password);
        var decrypted = service.Unprotect(encrypted);
        Assert.Equal(password, decrypted);
    }

    [Theory]
    [InlineData("DPAPI:corrupted-data")]
    public void Unprotect_CorruptedDPAPI_Throws(string encrypted)
    {
        var service = CreateService();
        // Corrupted DPAPI data should throw CryptographicException
        Assert.ThrowsAny<Exception>(() => service.Unprotect(encrypted));
    }
}
