using System.Security.Claims;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/dashboard/layout")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class DashboardLayoutController(AppDbContext db) : ControllerBase
{
    [HttpGet]
    public async Task<ActionResult<DashboardLayoutDto>> GetLayout()
    {
        var username = GetUsername();
        var layout = await db.DashboardLayouts.FirstOrDefaultAsync(l => l.Username == username)
            ?? await db.DashboardLayouts.FirstOrDefaultAsync(l => l.Username == "default");

        if (layout is null)
            return Ok(new DashboardLayoutDto(DefaultLayout));

        return Ok(new DashboardLayoutDto(layout.LayoutJson));
    }

    [HttpPut]
    public async Task<ActionResult<DashboardLayoutDto>> SaveLayout([FromBody] DashboardLayoutSaveDto dto)
    {
        var username = GetUsername();
        var layout = await db.DashboardLayouts.FirstOrDefaultAsync(l => l.Username == username);

        if (layout is null)
        {
            layout = new DashboardLayout { Username = username, LayoutJson = dto.LayoutJson, UpdatedAt = DateTime.UtcNow };
            db.DashboardLayouts.Add(layout);
        }
        else
        {
            layout.LayoutJson = dto.LayoutJson;
            layout.UpdatedAt = DateTime.UtcNow;
        }

        await db.SaveChangesAsync();
        return Ok(new DashboardLayoutDto(layout.LayoutJson));
    }

    [HttpDelete]
    public async Task<IActionResult> ResetLayout()
    {
        var username = GetUsername();
        var layout = await db.DashboardLayouts.FirstOrDefaultAsync(l => l.Username == username);
        if (layout is not null)
        {
            db.DashboardLayouts.Remove(layout);
            await db.SaveChangesAsync();
        }
        return NoContent();
    }

    private string GetUsername() =>
        User.FindFirst(ClaimTypes.Name)?.Value
        ?? User.FindFirst("preferred_username")?.Value
        ?? "default";

    private const string DefaultLayout = """
    [
      {"id":"stats","type":"stats","x":0,"y":0,"w":12,"h":1},
      {"id":"wan","type":"wan","x":0,"y":1,"w":12,"h":1},
      {"id":"latency","type":"latency","x":0,"y":2,"w":12,"h":2},
      {"id":"devices","type":"devices","x":0,"y":4,"w":12,"h":3}
    ]
    """;
}

public record DashboardLayoutDto(string LayoutJson);
public record DashboardLayoutSaveDto(string LayoutJson);
