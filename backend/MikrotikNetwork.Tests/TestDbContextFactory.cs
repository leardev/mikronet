using Microsoft.Data.Sqlite;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;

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
