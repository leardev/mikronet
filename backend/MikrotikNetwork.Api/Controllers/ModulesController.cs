using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.SignalR;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class ModulesController(AppDbContext db, ModuleSettings modules, IHubContext<NetworkHub> hub) : ControllerBase
{
    /// <summary>Every switchable module and whether it is enabled; viewers need this to build the navigation.</summary>
    [HttpGet]
    public async Task<ActionResult<IReadOnlyList<ModuleStateDto>>> GetModules()
    {
        var state = await ModuleSettings.LoadAsync(db, HttpContext?.RequestAborted ?? CancellationToken.None);
        return Ok(ToDto(state));
    }

    [HttpPut]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<IReadOnlyList<ModuleStateDto>>> UpdateModules(ModulesUpdateDto dto)
    {
        var unknown = dto.Modules.Keys.Where(k => !AppModules.All.Contains(k)).ToList();
        if (unknown.Count > 0)
            return Problem(statusCode: StatusCodes.Status400BadRequest, title: "Unknown module",
                detail: $"Unknown module(s): {string.Join(", ", unknown)}");

        foreach (var (module, enabled) in dto.Modules)
        {
            var key = AppModules.SettingKey(module);
            var value = enabled ? "true" : "false";
            var existing = await db.AppSettings.FindAsync(key);
            if (existing != null) existing.Value = value;
            else db.AppSettings.Add(new AppSetting { Key = key, Value = value });
        }

        var changes = string.Join(", ", dto.Modules.Select(kv => $"{kv.Key}={(kv.Value ? "on" : "off")}"));
        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "Modules", null, $"Modules: {changes}");
        await db.SaveChangesAsync();

        var state = await ModuleSettings.LoadAsync(db);
        modules.Set(state);
        return Ok(ToDto(state));
    }

    private static List<ModuleStateDto> ToDto(ModuleState state) =>
        [.. AppModules.All.Select(m => new ModuleStateDto(m, state.IsEnabled(m)))];
}
