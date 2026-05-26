var builder = DistributedApplication.CreateBuilder(args);

var postgres = builder.AddPostgres("postgres")
    .WithImage("timescale/timescaledb", "latest-pg18")
    .WithEnvironment("POSTGRES_DB", "mikrotik_network");

var db = postgres.AddDatabase("mikrotik-network", "mikrotik_network");

var backend = builder.AddDockerfile("backend", "../../backend", "Dockerfile")
    .WithHttpEndpoint(targetPort: 8080)
    .WithReference(db, "DefaultConnection")
    .WithEnvironment("ASPNETCORE_ENVIRONMENT", "Production")
    .WithEnvironment("SEED_DEMO_DATA", "true")
    .WithEnvironment("TEST_JWT_KEY", "e2e-test-signing-key-mikrotik-network-2025")
    .WithHttpHealthCheck("/api/v1/auth/status")
    .WaitFor(postgres);

var frontend = builder.AddDockerfile("frontend", "../../frontend", "Dockerfile")
    .WithHttpEndpoint(targetPort: 80)
    .WithHttpHealthCheck("/")
    .WaitFor(backend);

builder.Build().Run();
