using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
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
