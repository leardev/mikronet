using Microsoft.AspNetCore.SignalR;
using Microsoft.Data.Sqlite;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Services;
using Moq;

namespace MikrotikNetwork.Tests;

public static class TestDbContextFactory
{
    public static AppDbContext Create(string? dbName = null)
    {
        var connection = new SqliteConnection("DataSource=:memory:");
        connection.Open();

        var options = new DbContextOptionsBuilder<AppDbContext>()
            .UseSqlite(connection)
            .Options;

        var db = new AppDbContext(options);
        db.Database.EnsureCreated();
        return db;
    }
}

public static class MockHub
{
    public static IHubContext<NetworkHub> Create()
    {
        var mock = new Mock<IHubContext<NetworkHub>>();
        var mockClients = new Mock<IHubClients>();
        var mockClientProxy = new Mock<IClientProxy>();
        mockClients.Setup(c => c.All).Returns(mockClientProxy.Object);
        mockClients.Setup(c => c.Group(It.IsAny<string>())).Returns(mockClientProxy.Object);
        mock.Setup(h => h.Clients).Returns(mockClients.Object);
        return mock.Object;
    }
}
