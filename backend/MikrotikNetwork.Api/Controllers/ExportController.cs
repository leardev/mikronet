using System.Globalization;
using System.Text;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class ExportController(AppDbContext db) : ControllerBase
{
    [HttpGet("clients/csv")]
    public async Task<IActionResult> ExportClientsCsv()
    {
        var clients = await db.Clients.OrderBy(c => c.MacAddress).ToListAsync();
        var sb = new StringBuilder();
        sb.AppendLine("MacAddress,IpAddress,Ipv6Address,Hostname,DisplayName,Icon,MacVendor,Source,Interface,IsWired,IsConnected,TxRate,RxRate,TxBytes,RxBytes,FirstSeenAt,LastSeenAt");
        foreach (var c in clients)
        {
            sb.AppendLine(string.Join(",",
                Csv(c.MacAddress), Csv(c.IpAddress), Csv(c.Ipv6Address), Csv(c.Hostname),
                Csv(c.DisplayName), Csv(c.Icon), Csv(c.MacVendor), Csv(c.Source),
                Csv(c.Interface), c.IsWired?.ToString() ?? "", c.IsConnected,
                c.TxRate, c.RxRate, c.TxBytes, c.RxBytes,
                c.FirstSeenAt.ToString("o"), c.LastSeenAt.ToString("o")));
        }
        return File(Encoding.UTF8.GetBytes(sb.ToString()), "text/csv", "clients.csv");
    }

    [HttpGet("clients/json")]
    public async Task<IActionResult> ExportClientsJson()
    {
        var clients = await db.Clients.OrderBy(c => c.MacAddress).ToListAsync();
        return Ok(clients.Select(c => new
        {
            c.MacAddress, c.IpAddress, c.Ipv6Address, c.Hostname, c.DisplayName,
            c.Icon, c.MacVendor, c.Source, c.Interface, c.IsWired, c.IsConnected,
            c.TxRate, c.RxRate, c.TxBytes, c.RxBytes, c.FirstSeenAt, c.LastSeenAt
        }));
    }

    [HttpGet("traffic/csv")]
    public async Task<IActionResult> ExportTrafficCsv([FromQuery] int hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);
        var traffic = await db.TrafficEntries
            .Where(t => t.Timestamp >= since)
            .OrderByDescending(t => t.Timestamp)
            .Take(100_000)
            .ToListAsync();

        var sb = new StringBuilder();
        sb.AppendLine("Timestamp,Application,Protocol,Port,SourceIp,DestinationIp,DestinationDomain,DestinationAsn,DestinationCountry,TxBytes,RxBytes");
        foreach (var t in traffic)
        {
            sb.AppendLine(string.Join(",",
                t.Timestamp.ToString("o"), Csv(t.Application), Csv(t.Protocol), t.Port?.ToString() ?? "",
                Csv(t.SourceIp), Csv(t.DestinationIp), Csv(t.DestinationDomain),
                Csv(t.DestinationAsn), Csv(t.DestinationCountry), t.TxBytes, t.RxBytes));
        }
        return File(Encoding.UTF8.GetBytes(sb.ToString()), "text/csv", "traffic.csv");
    }

    [HttpGet("traffic/json")]
    public async Task<IActionResult> ExportTrafficJson([FromQuery] int hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);
        var traffic = await db.TrafficEntries
            .Where(t => t.Timestamp >= since)
            .OrderByDescending(t => t.Timestamp)
            .Take(100_000)
            .Select(t => new
            {
                t.Timestamp, t.Application, t.Protocol, t.Port,
                t.SourceIp, t.DestinationIp, t.DestinationDomain,
                t.DestinationAsn, t.DestinationCountry, t.TxBytes, t.RxBytes
            })
            .ToListAsync();
        return Ok(traffic);
    }

    [HttpGet("latency/csv")]
    public async Task<IActionResult> ExportLatencyCsv([FromQuery] int hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);
        var data = await db.LatencyMeasurements
            .Where(l => l.Timestamp >= since)
            .Include(l => l.MonitoredHost)
            .OrderByDescending(l => l.Timestamp)
            .Take(100_000)
            .ToListAsync();

        var sb = new StringBuilder();
        sb.AppendLine("Timestamp,Host,Label,LatencyMs,IsTimeout");
        foreach (var l in data)
        {
            sb.AppendLine(string.Join(",",
                l.Timestamp.ToString("o"), Csv(l.MonitoredHost.Host), Csv(l.MonitoredHost.Label),
                l.LatencyMs?.ToString(CultureInfo.InvariantCulture) ?? "", l.IsTimeout));
        }
        return File(Encoding.UTF8.GetBytes(sb.ToString()), "text/csv", "latency.csv");
    }

    [HttpGet("audit/csv")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<IActionResult> ExportAuditCsv([FromQuery] int days = 30)
    {
        var since = DateTime.UtcNow.AddDays(-days);
        var entries = await db.AuditLogEntries
            .Where(a => a.Timestamp >= since)
            .OrderByDescending(a => a.Timestamp)
            .Take(10_000)
            .ToListAsync();

        var sb = new StringBuilder();
        sb.AppendLine("Timestamp,Username,Action,EntityType,EntityId,IpAddress,Details");
        foreach (var a in entries)
        {
            sb.AppendLine(string.Join(",",
                a.Timestamp.ToString("o"), Csv(a.Username), Csv(a.Action),
                Csv(a.EntityType), Csv(a.EntityId), Csv(a.IpAddress), Csv(a.Details)));
        }
        return File(Encoding.UTF8.GetBytes(sb.ToString()), "text/csv", "audit.csv");
    }

    private static string Csv(string? value)
    {
        if (string.IsNullOrEmpty(value)) return "";
        if (value.Contains(',') || value.Contains('"') || value.Contains('\n'))
            return $"\"{value.Replace("\"", "\"\"")}\"";
        return value;
    }
}
