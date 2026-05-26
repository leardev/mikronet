namespace MikrotikNetwork.E2eTests.Infrastructure;

/// <summary>
/// Base class for desktop viewport e2e tests (1920×1080).
/// </summary>
public abstract class DesktopTestBase : E2eTestBase
{
    protected DesktopTestBase(AspireAppFixture app) : base(app) { }

    protected override BrowserNewContextOptions GetContextOptions() => new()
    {
        BaseURL = App.FrontendUrl,
        IgnoreHTTPSErrors = true,
        ViewportSize = new ViewportSize { Width = 1920, Height = 1080 },
    };
}
