namespace MikrotikNetwork.E2eTests.Infrastructure;

[CollectionDefinition(Name)]
public class E2eTestCollection : ICollectionFixture<AspireAppFixture>
{
    public const string Name = "E2E Tests";
}
