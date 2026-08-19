namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Bounds concurrent outbound hostname resolutions (favicon fetches, PTR reverse lookups).
/// Historically this had to fully serialize (concurrency 1): musl libc (used by the
/// aspnet:*-alpine base image) SIGSEGVs the whole process when getaddrinfo()/getnameinfo()
/// run concurrently from multiple threads — confirmed on prod 2026-08-10/15. The backend
/// image has since switched to the glibc-based aspnet:10.0 runtime (see backend/Dockerfile),
/// whose resolver is thread-safe, so this is now just a politeness/burst cap (avoid hammering
/// upstream DNS/favicon providers with hundreds of simultaneous requests) rather than a
/// crash-safety requirement.
///
/// Split into two separate gates (2026-08-19): a single shared gate let
/// <see cref="DevicePollingService"/>'s bulk PTR reverse-lookup sweep (up to 250 IPs per poll,
/// every few seconds per device) permanently monopolize all slots, starving interactive favicon
/// requests from <see cref="Controllers.IconsController"/> — the icons on the Clients/Traffic
/// pages appeared to never load. PTR lookups are a low-priority background job and now get their
/// own (smaller) gate so they can never block interactive icon fetches.
/// </summary>
public static class NativeResolverGate
{
    /// <summary>Favicon/icon fetches — interactive, must stay responsive for page loads.</summary>
    public static readonly SemaphoreSlim IconFetch = new(8, 8);

    /// <summary>PTR reverse-DNS lookups from the device polling background loop.</summary>
    public static readonly SemaphoreSlim PtrLookup = new(4, 4);
}


