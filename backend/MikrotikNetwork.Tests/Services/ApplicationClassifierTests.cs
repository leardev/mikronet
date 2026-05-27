using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class ApplicationClassifierTests : IClassFixture<ApplicationClassifierTests.SignaturesFixture>
{
    public class SignaturesFixture
    {
        public SignaturesFixture()
        {
            // Load actual signatures file once for all tests in this class
            var path = Path.Combine(AppContext.BaseDirectory, "..", "..", "..", "..", "MikrotikNetwork.Api", "Data", "app-signatures.json");
            if (File.Exists(path))
                ApplicationClassifier.LoadSignatures(path);
        }
    }

    public ApplicationClassifierTests(SignaturesFixture _) { }

    [Theory]
    [InlineData("TCP", 80, "HTTP")]
    [InlineData("TCP", 443, "HTTPS")]
    [InlineData("UDP", 443, "QUIC / HTTP3")]
    [InlineData("TCP", 22, "SSH")]
    [InlineData("TCP", 53, "DNS")]
    [InlineData("UDP", 53, "DNS")]
    [InlineData("TCP", 3389, "RDP")]
    [InlineData("TCP", 25, "Email (SMTP)")]
    [InlineData("TCP", 993, "Email (IMAP)")]
    [InlineData("TCP", 5432, "PostgreSQL")]
    [InlineData("TCP", 3306, "MySQL")]
    [InlineData("TCP", 6379, "Redis")]
    [InlineData("UDP", 51820, "WireGuard")]
    [InlineData("TCP", 1194, "OpenVPN")]
    [InlineData("TCP", 8728, "RouterOS API")]
    [InlineData("TCP", 8291, "Winbox")]
    [InlineData("TCP", 445, "SMB / CIFS")]
    [InlineData("TCP", 21, "FTP")]
    [InlineData("UDP", 123, "NTP")]
    [InlineData("UDP", 161, "SNMP")]
    [InlineData("TCP", 25565, "Minecraft")]
    [InlineData("TCP", 8006, "Proxmox VE")]
    [InlineData("TCP", 8123, "Home Assistant")]
    [InlineData("UDP", 9987, "TeamSpeak")]
    [InlineData("UDP", 5353, "mDNS")]
    [InlineData("TCP", 853, "DNS over TLS")]
    [InlineData("TCP", 179, "BGP")]
    [InlineData("TCP", 5000, "Synology DSM")]
    [InlineData("TCP", 1935, "RTMP (Streaming)")]
    [InlineData("TCP", 8443, "HTTPS (Alt)")]
    public void Classify_WellKnownPorts_ReturnsExpectedApp(string proto, int port, string expected)
    {
        var result = ApplicationClassifier.Classify(proto, port, null);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData("ICMP", null, "ICMP")]
    [InlineData("GRE", null, "GRE / VPN")]
    [InlineData("ESP", null, "IPSec VPN")]
    [InlineData("AH", null, "IPSec VPN")]
    [InlineData("OSPF", null, "OSPF")]
    [InlineData("IGMP", null, "IGMP")]
    public void Classify_ProtocolsWithoutPorts_ReturnsProtocolName(string proto, int? port, string expected)
    {
        var result = ApplicationClassifier.Classify(proto, port, null);
        Assert.Equal(expected, result);
    }

    [Fact]
    public void Classify_HighPort_ReturnsFallbackFormat()
    {
        var result = ApplicationClassifier.Classify("TCP", 40800, null);
        Assert.Equal("TCP/40800", result);
    }

    [Fact]
    public void Classify_PortZero_TreatsAsNoPort()
    {
        var result = ApplicationClassifier.Classify("TCP", 0, null);
        Assert.Equal("TCP", result);
    }

    [Fact]
    public void Classify_CaseInsensitiveProtocol()
    {
        var result = ApplicationClassifier.Classify("tcp", 443, null);
        Assert.Equal("HTTPS", result);
    }

    [Theory]
    [InlineData("UDP", 27015, "Steam")]
    [InlineData("UDP", 27030, "Steam")]
    [InlineData("TCP", 27036, "Steam")]
    [InlineData("TCP", 1119, "Battle.net")]
    [InlineData("TCP", 1120, "Battle.net")]
    [InlineData("TCP", 6672, "Epic Games")]
    [InlineData("TCP", 3074, "Xbox Live")]
    public void Classify_GamingPorts_ReturnsGame(string proto, int port, string expected)
    {
        var result = ApplicationClassifier.Classify(proto, port, null);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData("UDP", 67, "DHCP")]
    [InlineData("UDP", 68, "DHCP")]
    [InlineData("UDP", 546, "DHCPv6")]
    [InlineData("UDP", 547, "DHCPv6")]
    [InlineData("UDP", 514, "Syslog")]
    public void Classify_InfrastructurePorts(string proto, int port, string expected)
    {
        var result = ApplicationClassifier.Classify(proto, port, null);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData("TCP", 5900, "VNC")]
    [InlineData("TCP", 5905, "VNC")]
    [InlineData("TCP", 5909, "VNC")]
    public void Classify_VncRange(string proto, int port, string expected)
    {
        var result = ApplicationClassifier.Classify(proto, port, null);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData("TCP", 500, "IPSec VPN")]
    [InlineData("TCP", 4500, "IPSec VPN")]
    [InlineData("TCP", 1701, "L2TP VPN")]
    [InlineData("TCP", 1723, "PPTP VPN")]
    public void Classify_VpnPorts(string proto, int port, string expected)
    {
        var result = ApplicationClassifier.Classify(proto, port, null);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData("TCP", 2375, "Docker")]
    [InlineData("TCP", 2376, "Docker")]
    [InlineData("TCP", 6443, "Kubernetes API")]
    [InlineData("TCP", 2379, "etcd")]
    public void Classify_ContainerPorts(string proto, int port, string expected)
    {
        var result = ApplicationClassifier.Classify(proto, port, null);
        Assert.Equal(expected, result);
    }

    [Fact]
    public void RefineByAsn_NonRefinable_ReturnsOriginal()
    {
        // SSH is not refinable
        var result = ApplicationClassifier.RefineByAsn("SSH", "GOOGLE LLC", "google.com");
        Assert.Equal("SSH", result);
    }

    [Fact]
    public void RefineByAsn_NullValues_ReturnsOriginal()
    {
        var result = ApplicationClassifier.RefineByAsn("HTTPS", null, null);
        Assert.Equal("HTTPS", result);
    }

    [Fact]
    public void RefineByAsn_HighPortLabel_IsRefinable()
    {
        // TCP/40800 should be refinable
        var result = ApplicationClassifier.RefineByAsn("TCP/40800", null, null);
        Assert.Equal("TCP/40800", result); // no ASN data → stays the same
    }

    [Fact]
    public void RefineByDomain_NullDomain_ReturnsOriginal()
    {
        var result = ApplicationClassifier.RefineByDomain("HTTPS", null);
        Assert.Equal("HTTPS", result);
    }

    [Fact]
    public void RefineByDomain_NonRefinable_ReturnsOriginal()
    {
        var result = ApplicationClassifier.RefineByDomain("SSH", "google.com");
        Assert.Equal("SSH", result);
    }

    // === Signature-based refinement tests (require loaded signatures) ===

    [Theory]
    [InlineData("HTTPS", "netflix.com", "Netflix")]
    [InlineData("HTTPS", "google.com", "Google")]
    [InlineData("HTTPS", "facebook.com", "Facebook / Meta")]
    [InlineData("HTTPS", "discord.com", "Discord")]
    [InlineData("HTTPS", "spotify.com", "Spotify")]
    [InlineData("HTTPS", "twitch.tv", "Twitch")]
    [InlineData("HTTPS", "cloudflare.com", "Cloudflare")]
    [InlineData("HTTPS", "amazon.com", "Amazon / AWS")]
    [InlineData("HTTPS", "apple.com", "Apple")]
    [InlineData("QUIC / HTTP3", "youtube.com", "YouTube")]
    [InlineData("TCP/40800", "valvesoftware.com", "Steam")]
    public void RefineByAsn_WithSignatures_RefinesByAsDomain(string current, string asDomain, string expected)
    {
        var result = ApplicationClassifier.RefineByAsn(current, null, asDomain);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData("HTTPS", "GOOGLE LLC", "Google")]
    [InlineData("HTTPS", "NETFLIX INC", "Netflix")]
    [InlineData("HTTPS", "FACEBOOK, INC.", "Facebook / Meta")]
    [InlineData("HTTPS", "DISCORD INC.", "Discord")]
    public void RefineByAsn_WithSignatures_RefinesByAsNameKeyword(string current, string asName, string expected)
    {
        var result = ApplicationClassifier.RefineByAsn(current, asName, null);
        Assert.Equal(expected, result);
    }

    [Theory]
    [InlineData("HTTPS", "video.netflix.com", "Netflix")]
    [InlineData("HTTPS", "api.spotify.com", "Spotify")]
    [InlineData("HTTPS", "cdn.discordapp.com", "Discord")]
    [InlineData("HTTPS", "static.xx.fbcdn.net", "Facebook / Meta")]
    [InlineData("HTTPS", "upload.youtube.com", "YouTube")]
    public void RefineByDomain_WithSignatures_RefinesByDomainPattern(string current, string domain, string expected)
    {
        var result = ApplicationClassifier.RefineByDomain(current, domain);
        Assert.Equal(expected, result);
    }

    [Fact]
    public void RefineByAsn_AsDomainTakesPriorityOverAsName()
    {
        // Even if AS name contains "GOOGLE", asDomain "netflix.com" should win
        var result = ApplicationClassifier.RefineByAsn("HTTPS", "GOOGLE LLC", "netflix.com");
        Assert.Equal("Netflix", result);
    }

    [Theory]
    [InlineData("SSH")]
    [InlineData("DNS")]
    [InlineData("NTP")]
    [InlineData("RDP")]
    [InlineData("PostgreSQL")]
    public void RefineByAsn_KnownServices_NotRefinable(string service)
    {
        var result = ApplicationClassifier.RefineByAsn(service, "GOOGLE LLC", "google.com");
        Assert.Equal(service, result);
    }

    [Theory]
    [InlineData("TCP/5101")]
    [InlineData("UDP/8801")]
    [InlineData("TCP/40800")]
    public void RefineByAsn_HighPortLabels_AreRefinable(string label)
    {
        // High port labels should be refinable (returns different if signatures match)
        var result = ApplicationClassifier.RefineByAsn(label, "GOOGLE LLC", "google.com");
        Assert.Equal("Google", result); // refined by asDomain
    }

    [Fact]
    public void LoadSignatures_NonExistentFile_DoesNotThrow()
    {
        // Should not throw, just prints a warning
        ApplicationClassifier.LoadSignatures("/nonexistent/path/signatures.json");
    }

    [Fact]
    public void Classify_UnknownProtocol_NoPort_ReturnsProtocol()
    {
        var result = ApplicationClassifier.Classify("VRRP", null, null);
        Assert.Equal("VRRP", result);
    }

    [Fact]
    public void Classify_LowUnknownPort_ReturnsOther()
    {
        // Port < 1024, not recognized → "Other"
        var result = ApplicationClassifier.Classify("TCP", 7, null);
        Assert.Equal("Other", result);
    }
}
