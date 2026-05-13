using Microsoft.AspNetCore.DataProtection;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Encrypts and decrypts credentials using the .NET Data Protection API (AES-256-CBC + HMAC).
/// Handles migration from legacy Base64 encoding transparently.
/// </summary>
public class CredentialProtectionService
{
    private const string Purpose = "MikrotikNetwork.Credentials.v1";
    private const string ProtectedPrefix = "DPAPI:";
    private readonly IDataProtector _protector;

    public CredentialProtectionService(IDataProtectionProvider provider)
    {
        _protector = provider.CreateProtector(Purpose);
    }

    /// <summary>Encrypts a plaintext credential.</summary>
    public string Protect(string plaintext)
    {
        return ProtectedPrefix + _protector.Protect(plaintext);
    }

    /// <summary>
    /// Decrypts a credential. Transparently handles legacy Base64-encoded values
    /// by detecting the prefix and falling back to Base64 decode.
    /// </summary>
    public string Unprotect(string encrypted)
    {
        if (encrypted.StartsWith(ProtectedPrefix))
        {
            return _protector.Unprotect(encrypted[ProtectedPrefix.Length..]);
        }

        // Legacy migration: old values are plain Base64
        try
        {
            return System.Text.Encoding.UTF8.GetString(Convert.FromBase64String(encrypted));
        }
        catch
        {
            // If it's neither DPAPI nor valid Base64, return empty to avoid crash
            return string.Empty;
        }
    }

    /// <summary>
    /// Checks if a stored credential is using legacy Base64 encoding and needs migration.
    /// </summary>
    public bool IsLegacyEncoding(string encrypted) => !encrypted.StartsWith(ProtectedPrefix);

    /// <summary>Re-encrypts a legacy Base64 credential with DPAPI.</summary>
    public string MigrateLegacy(string legacyEncrypted)
    {
        var plaintext = Unprotect(legacyEncrypted);
        return Protect(plaintext);
    }
}
