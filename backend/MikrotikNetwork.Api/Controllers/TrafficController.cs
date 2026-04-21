using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
public class TrafficController(AppDbContext db) : ControllerBase
{
    [HttpGet("applications")]
    public async Task<ActionResult<TrafficSummaryDto>> GetByApplication([FromQuery] int hours = 24, [FromQuery] Guid? deviceId = null)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var query = db.TrafficEntries.Where(t => t.Timestamp >= since);
        if (deviceId.HasValue)
            query = query.Where(t => t.DeviceId == deviceId.Value);

        var grouped = await query
            .GroupBy(t => t.Application)
            .Select(g => new
            {
                Application = g.Key,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .ToListAsync();

        var totalTx = grouped.Sum(g => g.TxBytes);
        var totalRx = grouped.Sum(g => g.RxBytes);
        var grandTotal = totalTx + totalRx;

        var apps = grouped.Select(g => new TrafficByApplicationDto(
            g.Application,
            g.TxBytes,
            g.RxBytes,
            g.TxBytes + g.RxBytes,
            grandTotal > 0 ? Math.Round((double)(g.TxBytes + g.RxBytes) / grandTotal * 100, 1) : 0
        )).ToList();

        return Ok(new TrafficSummaryDto(totalTx, totalRx, apps));
    }

    [HttpGet("geo")]
    public async Task<ActionResult<IReadOnlyList<GeoTrafficCountryDto>>> GetGeoTraffic([FromQuery] int hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var result = await db.GeoTrafficSummaries
            .Where(g => g.BucketTime >= since)
            .GroupBy(g => new { g.CountryCode, g.CountryName })
            .Select(g => new GeoTrafficCountryDto(
                g.Key.CountryCode,
                g.Key.CountryName,
                g.Sum(x => x.TxBytes),
                g.Sum(x => x.RxBytes),
                g.Sum(x => x.ConnectionCount)
            ))
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .ToListAsync();

        return Ok(result);
    }
}
