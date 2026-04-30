using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class LatencyController(AppDbContext db) : ControllerBase
{
    [HttpGet("hosts")]
    public async Task<ActionResult<IReadOnlyList<MonitoredHostDto>>> GetHosts()
    {
        var hosts = await db.MonitoredHosts.OrderBy(h => h.SortOrder).ToListAsync();

        var result = new List<MonitoredHostDto>();
        foreach (var h in hosts)
        {
            var latest = await db.LatencyMeasurements
                .Where(l => l.MonitoredHostId == h.Id)
                .OrderByDescending(l => l.Timestamp)
                .FirstOrDefaultAsync();

            result.Add(new MonitoredHostDto(h.Id, h.Label, h.Host, h.Enabled, h.SortOrder, latest?.LatencyMs));
        }

        return Ok(result);
    }

    [HttpGet("hosts/{id:guid}")]
    public async Task<ActionResult<LatencyHostDetailDto>> GetHostDetail(Guid id, [FromQuery] double hours = 24)
    {
        var host = await db.MonitoredHosts.FindAsync(id);
        if (host is null) return NotFound();

        var since = DateTime.UtcNow.AddHours(-hours);
        var measurements = await db.LatencyMeasurements
            .Where(l => l.MonitoredHostId == id && l.Timestamp >= since)
            .OrderBy(l => l.Timestamp)
            .Select(l => new LatencyDataPointDto(l.Timestamp, l.LatencyMs, l.IsTimeout))
            .ToListAsync();

        // Downsample to ~200 points for chart rendering performance
        const int maxPoints = 200;
        if (measurements.Count > maxPoints)
        {
            var step = (double)measurements.Count / maxPoints;
            var downsampled = new List<LatencyDataPointDto>(maxPoints);
            for (var i = 0; i < maxPoints; i++)
            {
                var startIdx = (int)(i * step);
                var endIdx = (int)((i + 1) * step);
                if (endIdx > measurements.Count) endIdx = measurements.Count;

                // For each bucket, pick the measurement with the max latency (preserves spikes)
                var best = measurements[startIdx];
                for (var j = startIdx + 1; j < endIdx; j++)
                {
                    if ((measurements[j].LatencyMs ?? 0) > (best.LatencyMs ?? 0))
                        best = measurements[j];
                }
                downsampled.Add(best);
            }
            measurements = downsampled;
        }

        var latest = measurements.LastOrDefault();
        var hostDto = new MonitoredHostDto(host.Id, host.Label, host.Host, host.Enabled, host.SortOrder, latest?.LatencyMs);

        return Ok(new LatencyHostDetailDto(hostDto, measurements));
    }

    [HttpPost("hosts")]
    public async Task<ActionResult<MonitoredHostDto>> CreateHost([FromBody] MonitoredHostCreateDto dto)
    {
        var host = new MonitoredHost
        {
            Id = Guid.NewGuid(),
            Label = dto.Label,
            Host = dto.Host,
            SortOrder = dto.SortOrder,
            Enabled = true
        };

        db.MonitoredHosts.Add(host);
        await db.SaveChangesAsync();

        return CreatedAtAction(nameof(GetHostDetail), new { id = host.Id },
            new MonitoredHostDto(host.Id, host.Label, host.Host, host.Enabled, host.SortOrder, null));
    }

    [HttpDelete("hosts/{id:guid}")]
    public async Task<IActionResult> DeleteHost(Guid id)
    {
        var host = await db.MonitoredHosts.FindAsync(id);
        if (host is null) return NotFound();

        db.MonitoredHosts.Remove(host);
        await db.SaveChangesAsync();
        return NoContent();
    }
}
