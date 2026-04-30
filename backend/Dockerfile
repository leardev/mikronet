FROM mcr.microsoft.com/dotnet/sdk:10.0 AS build
WORKDIR /src

COPY MikrotikNetwork.slnx .
COPY MikrotikNetwork.Api/MikrotikNetwork.Api.csproj MikrotikNetwork.Api/
COPY MikrotikNetwork.Tests/MikrotikNetwork.Tests.csproj MikrotikNetwork.Tests/
RUN dotnet restore

COPY . .
RUN dotnet publish MikrotikNetwork.Api/MikrotikNetwork.Api.csproj -c Release -o /app/publish --no-restore

FROM mcr.microsoft.com/dotnet/aspnet:10.0 AS runtime
WORKDIR /app
EXPOSE 8080

RUN apt-get update && apt-get install -y --no-install-recommends \
    libkrb5-3 curl \
    && rm -rf /var/lib/apt/lists/*

ENV ASPNETCORE_URLS=http://+:8080
ENV ASPNETCORE_ENVIRONMENT=Production

COPY --from=build /app/publish .
ENTRYPOINT ["dotnet", "MikrotikNetwork.Api.dll"]
