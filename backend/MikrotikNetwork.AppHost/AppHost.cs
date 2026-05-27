var builder = DistributedApplication.CreateBuilder(args);

var postgres = builder.AddPostgres("postgres")
    .WithImage("timescale/timescaledb", "latest-pg18")
    .WithEnvironment("POSTGRES_DB", "mikrotik_network");

var db = postgres.AddDatabase("mikrotik-network", "mikrotik_network");

var backend = builder.AddProject<Projects.MikrotikNetwork_Api>("backend", launchProfileName: "http")
    .WithReference(db, "DefaultConnection")
    .WithEnvironment("ASPNETCORE_ENVIRONMENT", "Production")
    .WithEnvironment("SEED_DEMO_DATA", "true")
    .WithEnvironment("TEST_JWT_KEY", "e2e-test-signing-key-mikrotik-network-2025")
    .WithEnvironment("Dns__SyslogPort", "0")
    .WithHttpHealthCheck("/api/v1/auth/status")
    .WaitFor(postgres);

var frontend = builder.AddViteApp("frontend", "../../frontend")
    .WithNpm(install: false)
    .WithExternalHttpEndpoints()
    .WithEnvironment("API_TARGET", backend.GetEndpoint("http"))
    .WithHttpHealthCheck("/")
    .WaitFor(backend);

builder.Build().Run();
