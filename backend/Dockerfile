FROM mcr.microsoft.com/dotnet/sdk:10.0 AS build
WORKDIR /src

COPY MikrotikNetwork.slnx .
COPY MikrotikNetwork.Api/MikrotikNetwork.Api.csproj MikrotikNetwork.Api/
COPY MikrotikNetwork.Tests/MikrotikNetwork.Tests.csproj MikrotikNetwork.Tests/
RUN dotnet restore

COPY . .
RUN dotnet publish MikrotikNetwork.Api/MikrotikNetwork.Api.csproj -c Release -o /app/publish --no-restore

FROM mcr.microsoft.com/dotnet/aspnet:10.0-alpine AS runtime
WORKDIR /app
EXPOSE 8080

RUN apk add --no-cache curl krb5-libs

ENV ASPNETCORE_URLS=http://+:8080
ENV ASPNETCORE_ENVIRONMENT=Production

COPY --from=build /app/publish .
ENTRYPOINT ["dotnet", "MikrotikNetwork.Api.dll"]
