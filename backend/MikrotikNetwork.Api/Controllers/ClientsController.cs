using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
public class ClientsController(AppDbContext db) : ControllerBase
{
    [HttpGet]
    public async Task<ActionResult<IReadOnlyList<ArpEntryDto>>> GetAll([FromQuery] Guid? deviceId = null, [FromQuery] string? search = null)
    {
        var query = db.ArpEntries.Include(a => a.Device).AsQueryable();

        if (deviceId.HasValue)
            query = query.Where(a => a.DeviceId == deviceId.Value);

        if (!string.IsNullOrWhiteSpace(search))
        {
            var term = search.Trim().ToLower();
            query = query.Where(a =>
                a.IpAddress.ToLower().Contains(term) ||
                a.MacAddress.ToLower().Contains(term) ||
                (a.Hostname != null && a.Hostname.ToLower().Contains(term)));
        }

        var entries = await query
            .OrderBy(a => a.IpAddress)
            .Select(a => new ArpEntryDto(
                a.Id,
                a.DeviceId,
                a.Device.Name,
                a.IpAddress,
                a.MacAddress,
                a.Interface,
                a.Hostname,
                a.IsComplete,
                a.LastSeenAt
            ))
            .ToListAsync();

        return Ok(entries);
    }
}
