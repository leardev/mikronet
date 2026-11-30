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

    // === Port / protocol only ===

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
    [InlineData("UDP", 27015, "Steam")]
    [InlineData("UDP", 27030, "Steam")]
    [InlineData("TCP", 27036, "Steam")]
    [InlineData("TCP", 1119, "Battle.net")]
    [InlineData("TCP", 3074, "Xbox Live")]
    [InlineData("UDP", 67, "DHCP")]
    [InlineData("UDP", 547, "DHCPv6")]
    [InlineData("UDP", 514, "Syslog")]
    [InlineData("TCP", 5900, "VNC")]
    [InlineData("TCP", 5909, "VNC")]
    [InlineData("TCP", 4500, "IPSec VPN")]
    [InlineData("TCP", 1701, "L2TP VPN")]
    [InlineData("TCP", 2375, "Docker")]
    [InlineData("TCP", 6443, "Kubernetes API")]
    [InlineData("TCP", 2379, "etcd")]
    public void Classify_WellKnownPorts_ReturnsExpectedApp(string proto, int port, string expected)
    {
        Assert.Equal(expected, ApplicationClassifier.Classify(proto, port));
    }

    [Theory]
    [InlineData("ICMP", null, "ICMP")]
    [InlineData("GRE", null, "GRE / VPN")]
    [InlineData("ESP", null, "IPSec VPN")]
    [InlineData("OSPF", null, "OSPF")]
    [InlineData("IGMP", null, "IGMP")]
    [InlineData("VRRP", null, "VRRP")]
    public void Classify_ProtocolsWithoutPorts_ReturnsProtocolName(string proto, int? port, string expected)
    {
        Assert.Equal(expected, ApplicationClassifier.Classify(proto, port));
    }

    [Theory]
    [InlineData("ICMP")]
    [InlineData("ICMPV6")]
    public void Classify_Icmp_IsNeverNamedAfterThePeer(string protocol)
    {
        // A ping to a RIPE Atlas anchor hosted by Anexia, or to Google, is still just ICMP
        Assert.Equal("ICMP", ApplicationClassifier.Classify(protocol, null, asName: "Anexia Cloud Solutions GmbH",
            hostname: "at-lei-as40980-client.anchors.atlas.ripe.net"));
        Assert.Equal("ICMP", ApplicationClassifier.Classify(protocol, null, asName: "Google LLC", asDomain: "google.com"));
    }

    [Fact]
    public void Classify_HighPort_ReturnsFallbackFormat()
    {
        Assert.Equal("TCP/40800", ApplicationClassifier.Classify("TCP", 40800));
    }

    [Fact]
    public void Classify_UnknownLowPort_KeepsProtocolAndPort()
    {
        // Unknown ports stay visible instead of being lumped into a generic bucket
        Assert.Equal("TCP/7", ApplicationClassifier.Classify("TCP", 7));
    }

    [Fact]
    public void Classify_PortZero_TreatsAsNoPort()
    {
        Assert.Equal("TCP", ApplicationClassifier.Classify("TCP", 0));
    }

    [Fact]
    public void Classify_CaseInsensitiveProtocol()
    {
        Assert.Equal("HTTPS", ApplicationClassifier.Classify("tcp", 443));
    }

    [Fact]
    public void Classify_SourcePort_IdentifiesGtaV()
    {
        // GTA V pins a fixed local/ephemeral UDP source port (6672) rather than a well-known
        // destination port, so it must be classified via sourcePort, not the destination port.
        Assert.Equal("GTA V", ApplicationClassifier.Classify("UDP", 51234, sourcePort: 6672));
    }

    [Fact]
    public void Classify_SourcePort_DoesNotMatchWithoutIt()
    {
        Assert.Equal("UDP/51234", ApplicationClassifier.Classify("UDP", 51234));
    }

    // === ASN evidence ===

    [Theory]
    [InlineData("netflix.com", "Netflix")]
    [InlineData("google.com", "Google")]
    [InlineData("facebook.com", "Facebook / Meta")]
    [InlineData("discord.com", "Discord")]
    [InlineData("apple.com", "Apple")]
    public void Classify_GenericPort_RefinedByAsDomain(string asDomain, string expected)
    {
        Assert.Equal(expected, ApplicationClassifier.Classify("TCP", 443, asDomain: asDomain));
    }

    [Theory]
    [InlineData("GOOGLE LLC", "Google")]
    [InlineData("NETFLIX INC", "Netflix")]
    [InlineData("FACEBOOK, INC.", "Facebook / Meta")]
    public void Classify_GenericPort_RefinedByAsName(string asName, string expected)
    {
        Assert.Equal(expected, ApplicationClassifier.Classify("TCP", 443, asName: asName));
    }

    [Fact]
    public void Classify_AsDomainOutranksAsName()
    {
        Assert.Equal("Netflix", ApplicationClassifier.Classify("TCP", 443, asName: "GOOGLE LLC", asDomain: "netflix.com"));
    }

    [Fact]
    public void Classify_UnknownHighPort_RefinedByAsn()
    {
        Assert.Equal("Google", ApplicationClassifier.Classify("TCP", 40800, asName: "GOOGLE LLC", asDomain: "google.com"));
    }

    [Theory]
    [InlineData("TCP", 22, "SSH")]
    [InlineData("TCP", 53, "DNS")]
    [InlineData("UDP", 123, "NTP")]
    [InlineData("TCP", 3389, "RDP")]
    [InlineData("TCP", 5432, "PostgreSQL")]
    public void Classify_ServicePortsOutrankAsn(string proto, int port, string expected)
    {
        Assert.Equal(expected, ApplicationClassifier.Classify(proto, port, "GOOGLE LLC", "google.com"));
    }

    // === Hostname evidence ===

    [Theory]
    [InlineData("video.netflix.com", "Netflix")]
    [InlineData("api.spotify.com", "Spotify")]
    [InlineData("cdn.discordapp.com", "Discord")]
    [InlineData("static.xx.fbcdn.net", "Facebook / Meta")]
    [InlineData("upload.youtube.com", "YouTube")]
    public void Classify_GenericPort_RefinedByHostname(string hostname, string expected)
    {
        Assert.Equal(expected, ApplicationClassifier.Classify("TCP", 443, hostname: hostname));
    }

    [Fact]
    public void Classify_HostnameOutranksAsn()
    {
        // Netflix served from an Akamai ASN is still Netflix
        var result = ApplicationClassifier.Classify("TCP", 443, "AKAMAI TECHNOLOGIES", "akamai.com", "ipv4-c001.fra001.netflix.com");
        Assert.Equal("Netflix", result);
    }

    [Fact]
    public void Classify_LongestHostnameFragmentWins()
    {
        Assert.Equal("Apple Push Notifications",
            ApplicationClassifier.Classify("TCP", 443, hostname: "courier.push.apple.com"));
    }

    [Fact]
    public void Classify_LongestHostKeywordWins()
    {
        // The "apple" and "push.apple" keyword rules are both scoped to the Akamai ASN
        Assert.Equal("Apple Push Notifications",
            ApplicationClassifier.Classify("TCP", 443, "AKAMAI TECHNOLOGIES", "akamai.com", "courier.push.apple.com.akadns.net"));
    }

    [Fact]
    public void Classify_CdnWrapperHostname_ResolvesToOrigin()
    {
        var result = ApplicationClassifier.Classify("TCP", 443, "CLOUDFLARE", "cloudflare.com", "video.twimg.com.cdn.cloudflare.net");
        Assert.Equal("X / Twitter", result);
    }

    // === Combined signals ===

    [Fact]
    public void Classify_AsnScopedPortRule_BeatsBothSignalsAlone()
    {
        // TCP/5223 alone is generic XMPP, apple.com alone is just "Apple"
        Assert.Equal("Apple Push Notifications",
            ApplicationClassifier.Classify("TCP", 5223, "APPLE INC.", "apple.com"));
        Assert.Equal("XMPP / Game Chat", ApplicationClassifier.Classify("TCP", 5223));
        Assert.Equal("Apple", ApplicationClassifier.Classify("TCP", 443, asDomain: "apple.com"));
    }

    [Fact]
    public void Classify_HostKeywordScopedByAsn_BeatsParentCompanyDomain()
    {
        var result = ApplicationClassifier.Classify("TCP", 443, "FACEBOOK, INC.", "facebook.com", "whatsapp-cdn-shv-01-fra3.fbcdn.net");
        Assert.Equal("WhatsApp", result);
    }

    [Fact]
    public void Classify_HostKeywordScopedByHostDomain_WorksWithIspAsn()
    {
        // ISP-hosted Meta cache: the ASN belongs to the ISP, only the hostname identifies the service
        var result = ApplicationClassifier.Classify("TCP", 443, "SOME ISP AG", "some-isp.de", "instagram.fbre2-2.fna.fbcdn.net");
        Assert.Equal("Instagram", result);
    }

    // === Explain ===

    [Fact]
    public void Explain_ReturnsWinnerAndCandidates()
    {
        var result = ApplicationClassifier.Explain("TCP", 5223, "APPLE INC.", "apple.com");

        Assert.Equal("Apple Push Notifications", result.App);
        Assert.Equal("rules", result.Source);
        Assert.Contains(result.Candidates, c => c.App == "Apple");
        Assert.Contains(result.Candidates, c => c.App == "XMPP / Game Chat");
        Assert.All(result.Candidates, c => Assert.NotEmpty(c.Evidence));
        Assert.Equal(result.Candidates.Max(c => c.Score), result.Candidates.First().Score);
    }

    [Fact]
    public void Explain_NoMatch_ReportsFallback()
    {
        var result = ApplicationClassifier.Explain("TCP", 40800);

        Assert.Equal("TCP/40800", result.App);
        Assert.Equal("fallback", result.Source);
    }

    // === Forward DNS vs PTR ===

    [Fact]
    public void Classify_ReverseDnsHostname_CountsLessThanForwardDns()
    {
        // The same hostname is weaker evidence when it only comes from a PTR record
        var forward = ApplicationClassifier.Explain("TCP", 443, "AKAMAI-AS", "akamai.com", "e6858.dscx.akamaiedge.net");
        var reverse = ApplicationClassifier.Explain("TCP", 443, "AKAMAI-AS", "akamai.com", "e6858.dscx.akamaiedge.net",
            hostnameFromReverseDns: true);

        var forwardScore = forward.Candidates.Max(c => c.Score);
        var reverseScore = reverse.Candidates.Max(c => c.Score);
        Assert.True(reverseScore < forwardScore, $"PTR score {reverseScore} should be below forward score {forwardScore}");
    }

    [Fact]
    public void Classify_ForwardDnsBeatsHosterPtrName()
    {
        // A PTR name pointing at the hoster must not outrank what the client actually resolved
        Assert.Equal("Netflix",
            ApplicationClassifier.Classify("TCP", 443, "AKAMAI-AS", "akamai.com", "ipv4-c001.fra001.ix.nflxvideo.net"));
        Assert.Equal("Akamai CDN",
            ApplicationClassifier.Classify("TCP", 443, "AKAMAI-AS", "akamai.com",
                "a23-45-67-89.deploy.static.akamaitechnologies.com", hostnameFromReverseDns: true));
    }

    [Fact]
    public void LoadSignatures_NonExistentFile_DoesNotThrow()
    {
        ApplicationClassifier.LoadSignatures("/nonexistent/path/signatures.json");
    }

    // === Real-world samples ===
    // proto, port, AS name, AS domain, reverse DNS hostname -> expected application.
    // Add a row here whenever a misclassification is fixed in app-signatures.json.

    [Theory]
    // Streaming served from the provider's own ASN and from ISP/CDN caches
    [InlineData("TCP", 443, "NETFLIX-ASN", "netflix.com", "ipv4-c001.fra001.ix.nflxvideo.net", "Netflix")]
    [InlineData("UDP", 443, "GOOGLE", "google.com", "rr1---sn-4g5e6nez.googlevideo.com", "YouTube")]
    [InlineData("TCP", 443, "AKAMAI-AS", "akamai.com", "audio-ak-spotify-com.akamaized.net", "Spotify")]
    [InlineData("TCP", 443, "AMAZON-02", "amazonaws.com", "video-weaver.fra05.hls.ttvnw.net", "Twitch")]
    [InlineData("TCP", 443, "AMAZON-02", "amazonaws.com", "atv-ps-eu.amazonvideo.com", "Amazon Prime Video")]
    // Meta properties hosted under shared parent domains
    [InlineData("TCP", 443, "FACEBOOK", "facebook.com", "instagram.fbre2-1.fna.fbcdn.net", "Instagram")]
    [InlineData("TCP", 443, "FACEBOOK", "facebook.com", "whatsapp-cdn-shv-01-fra3.fbcdn.net", "WhatsApp")]
    [InlineData("TCP", 443, "FACEBOOK", "facebook.com", "edge-mqtt-shv-01-fra3.facebook.com", "Facebook / Meta")]
    // Google product split
    [InlineData("TCP", 443, "GOOGLE", "google.com", "mail.google.com", "Gmail")]
    [InlineData("TCP", 5228, "GOOGLE", "google.com", null, "Firebase Cloud Messaging")]
    [InlineData("TCP", 443, "GOOGLE", "google.com", "fonts.gstatic.com", "Google Fonts")]
    [InlineData("UDP", 53, "GOOGLE", "google.com", "dns.google", "DNS")]
    // Apple
    [InlineData("TCP", 5223, "APPLE-ENGINEERING", "apple.com", null, "Apple Push Notifications")]
    [InlineData("TCP", 443, "APPLE-ENGINEERING", "apple.com", "swcdn.apple.com", "Apple Updates")]
    [InlineData("TCP", 443, "CLOUDFLARENET", "cloudflare.com", "mask-h2.icloud.com", "iCloud Private Relay")]
    // Infrastructure and self-hosted services keep their protocol identity
    [InlineData("TCP", 22, "HETZNER-AS", "hetzner.com", "static.1.2.3.4.clients.your-server.de", "SSH")]
    [InlineData("TCP", 8007, "OVH SAS", "ovh.com", null, "Proxmox Backup Server")]
    [InlineData("TCP", 32400, null, null, null, "Plex Media Server")]
    [InlineData("UDP", 41641, null, null, null, "Tailscale")]
    [InlineData("TCP", 6881, null, null, null, "BitTorrent")]
    // Ephemeral UDP ports that collide with legacy defaults must not outrank the peer's ASN:
    // cloud gaming / WebRTC media picks ports in the traceroute and RTP ranges.
    [InlineData("UDP", 33442, "AMAZON-02", "amazonaws.com", null, "Amazon / AWS")]
    [InlineData("UDP", 33451, "Amazon.com, Inc.", "amazonaws.com", "ec2-18-194-207-108.eu-central-1.compute.amazonaws.com", "Amazon / AWS")]
    [InlineData("UDP", 50012, "AMAZON-02", "amazonaws.com", null, "Amazon / AWS")]
    [InlineData("UDP", 16400, "GOOGLE", "google.com", null, "Google")]
    // ...but with no other evidence the legacy meaning still stands
    [InlineData("UDP", 33442, null, null, null, "Traceroute")]
    [InlineData("UDP", 33435, "B.Root-Server-OPS", null, "b.root-servers.net", "Traceroute")]
    [InlineData("UDP", 16400, null, null, null, "RTP (VoIP)")]
    // The 50000-50100 "TeamSpeak voice" range was dropped: it is pure ephemeral noise
    [InlineData("UDP", 50012, null, null, null, "UDP/50012")]
    [InlineData("UDP", 443, "AMAZON-02", "amazonaws.com", "luna.amazon.com", "Amazon Luna")]
    // Apple software distribution hides behind the aaplimg.com cache domain
    [InlineData("TCP", 443, "APPLE-ENGINEERING", "apple.com", "updates.g.aaplimg.com", "Apple Updates")]
    [InlineData("TCP", 443, "APPLE-ENGINEERING", "apple.com", "swcdn.g.aaplimg.com", "Apple Updates")]
    [InlineData("TCP", 443, "APPLE-ENGINEERING", "apple.com", "iosapps.itunes.g.aaplimg.com", "App Store")]
    // Fastly's MASQUE relay fronts both iCloud Private Relay and Firefox VPN — name the relay, not a vendor
    [InlineData("TCP", 2499, "FASTLY", "fastly.com", "muc139.m1.fastly-masque.net", "MASQUE Proxy (Fastly)")]
    [InlineData("TCP", 443, "FASTLY", "fastly.com", "mask-h2.icloud.com", "iCloud Private Relay")]
    // A brand behind a transport port: the domain must beat the bare protocol
    [InlineData("TCP", 8883, "AMAZON-02", "amazonaws.com", "m1.tuyaeu.com", "Tuya Smart")]
    [InlineData("TCP", 8883, "AMAZON-02", "amazonaws.com", null, "MQTT")]
    [InlineData("UDP", 4500, "DTAG", "telekom.de", "epdg.epc.mnc001.mcc262.pub.3gppnetwork.org", "Wi-Fi Calling")]
    [InlineData("UDP", 4500, "AMAZON-02", "amazonaws.com", null, "IPSec VPN")]
    [InlineData("UDP", 443, "GOOGLE", "google.com", "keyhole.l.google.com", "Google Earth")]
    // ASN-only knowledge is still better than a bare port
    [InlineData("TCP", 443, "CLOUDFLARENET", "cloudflare.com", null, "Cloudflare")]
    [InlineData("TCP", 443, "OVH SAS", "ovh.com", null, "OVHcloud")]
    [InlineData("TCP", 80, null, null, null, "HTTP")]
    // Samples from exported traffic that previously fell back to a bare port or a broad ASN label
    [InlineData("TCP", 135, null, null, "dc01.focken.loc", "MS-RPC")]
    [InlineData("TCP", 3000, "Atruvia AG", null, "fints1.atruvia.de", "FinTS / HBCI Banking")]
    [InlineData("TCP", 3000, "EWE TEL GmbH", null, "hbci.olb.de", "FinTS / HBCI Banking")]
    [InlineData("TCP", 5001, null, null, "pbx01.focken.loc", "3CX Phone System")]
    [InlineData("TCP", 5001, null, null, "surveillance01.focken.loc", "Synology Surveillance Station")]
    [InlineData("TCP", 5001, null, null, null, "Synology DSM (HTTPS)")]
    [InlineData("TCP", 11443, null, null, "unifi01.appeldorn.loc", "UniFi")]
    [InlineData("TCP", 8000, null, null, "cmk01.int.leardev.de", "CheckMK Agent")]
    [InlineData("TCP", 443, "Cloudflare, Inc.", "cloudflare.com", "speed.cloudflare.com", "Cloudflare Speed Test")]
    [InlineData("UDP", 443, "Apple Inc.", "apple.com", "mask.apple-dns.net", "iCloud Private Relay")]
    // A router's DynDNS name (MyFRITZ!) is not an application: the port label stays
    [InlineData("UDP", 61792, "EWE TEL GmbH", null, "14wfaz6q0fzha8zt.myfritz.net", "UDP/61792")]
    [InlineData("UDP", 5102, "EWE TEL GmbH", null, "hg309gq06nz.sn.mynetname.net", "MikroTik")]
    [InlineData("TCP", 8876, "Google LLC", "google.com", "push.myteamspeak.com", "TeamSpeak")]
    [InlineData("TCP", 443, "Google LLC", "google.com", "us5.datadoghq.com", "Datadog")]
    [InlineData("TCP", 443, "Microsoft Corporation", "microsoft.com", "zne1-ib.adnxs.com", "Xandr (Microsoft Advertising)")]
    [InlineData("TCP", 443, "Amazon.com, Inc.", "amazonaws.com", "v2.homeconnectegw.com", "Home Connect")]
    [InlineData("TCP", 443, "Cloudflare, Inc.", "cloudflare.com", "eventtracking-eu1.hubapi.com", "HubSpot")]
    public void Classify_RealWorldSamples(string proto, int port, string? asName, string? asDomain, string? host, string expected)
    {
        Assert.Equal(expected, ApplicationClassifier.Classify(proto, port, asName, asDomain, host));
    }
}
