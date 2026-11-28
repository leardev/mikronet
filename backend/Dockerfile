FROM mcr.microsoft.com/dotnet/sdk:11.0 AS build
WORKDIR /src

COPY MikrotikNetwork.Api/MikrotikNetwork.Api.csproj MikrotikNetwork.Api/
RUN dotnet restore MikrotikNetwork.Api/MikrotikNetwork.Api.csproj

COPY MikrotikNetwork.Api/ MikrotikNetwork.Api/
RUN dotnet publish MikrotikNetwork.Api/MikrotikNetwork.Api.csproj -c Release -o /app/publish --no-restore

FROM mcr.microsoft.com/dotnet/aspnet:11.0 AS runtime
WORKDIR /app
EXPOSE 8080

# Debian/glibc runtime, not *-alpine/musl: musl's getaddrinfo()/getnameinfo() are not safe
# under concurrent resolution, so this also removes that risk instead of just working around
# it (see NativeResolverGate). tini is the actual fix for the exit-139 crash loop, though:
# running dotnet directly as PID 1 hits Linux's special PID-1 signal-disposition rules, which
# corrupt CoreCLR's normal SIGABRT unhandled-exception termination into what looks like a
# SIGSEGV (exit 139) for ANY unhandled exception, not just native/DNS ones — reproduced
# locally with a trivial `throw` app: PID 1 -> exit 139, `docker run --init` (tini as PID 1)
# -> exit 134 as expected. tini as the real entrypoint fixes this the same way --init does.
RUN apt-get update \
    && apt-get install -y --no-install-recommends tini curl libkrb5-3 libgssapi-krb5-2 \
    && rm -rf /var/lib/apt/lists/*

ENV ASPNETCORE_URLS=http://+:8080
ENV ASPNETCORE_ENVIRONMENT=Production

COPY --from=build /app/publish .
ENTRYPOINT ["/usr/bin/tini", "--", "dotnet", "MikrotikNetwork.Api.dll"]
