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
/// </summary>
public static class NativeResolverGate
{
    public static readonly SemaphoreSlim Instance = new(8, 8);
}

