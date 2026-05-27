using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;

namespace MikrotikNetwork.Api.Services;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class LogsController(RouterLogStreamService logStream) : ControllerBase
{
    /// <summary>Returns the buffered recent router log entries (newest first).</summary>
    [HttpGet]
    public ActionResult<LogsResponseDto> GetLogs()
    {
        var entries = logStream.GetRecentLogs();
        return Ok(new LogsResponseDto(entries, logStream.IsConnected));
    }
}

public record LogsResponseDto(IReadOnlyList<RouterLogEntry> Entries, bool Connected);
