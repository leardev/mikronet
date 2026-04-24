using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
public class SettingsController(AppDbContext db) : ControllerBase
{
    [HttpGet]
    public async Task<ActionResult<AppSettingsDto>> GetSettings()
    {
        var settings = await db.AppSettings.ToDictionaryAsync(s => s.Key, s => s.Value);
        return Ok(new AppSettingsDto(
            DnsEnrichment: settings.GetValueOrDefault("traffic.dnsEnrichment", "true") == "true"
        ));
    }

    [HttpPut]
    public async Task<ActionResult<AppSettingsDto>> UpdateSettings(AppSettingsUpdateDto dto)
    {
        if (dto.DnsEnrichment.HasValue)
            await UpsertAsync("traffic.dnsEnrichment", dto.DnsEnrichment.Value ? "true" : "false");

        await db.SaveChangesAsync();
        return await GetSettings();
    }

    private async Task UpsertAsync(string key, string value)
    {
        var existing = await db.AppSettings.FindAsync(key);
        if (existing != null)
            existing.Value = value;
        else
            db.AppSettings.Add(new AppSetting { Key = key, Value = value });
    }
}
