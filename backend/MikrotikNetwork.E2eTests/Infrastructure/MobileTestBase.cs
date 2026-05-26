namespace MikrotikNetwork.E2eTests.Infrastructure;

/// <summary>
/// Base class for mobile viewport e2e tests (Pixel 10 Pro — 412×915).
/// </summary>
public abstract class MobileTestBase : E2eTestBase
{
    protected MobileTestBase(AspireAppFixture app) : base(app) { }

    protected override BrowserNewContextOptions GetContextOptions() => new()
    {
        BaseURL = App.FrontendUrl,
        IgnoreHTTPSErrors = true,
        ViewportSize = new ViewportSize { Width = 412, Height = 915 },
        DeviceScaleFactor = 2.625f,
        IsMobile = true,
        HasTouch = true,
        UserAgent = "Mozilla/5.0 (Linux; Android 16; Pixel 10 Pro) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.39 Mobile Safari/537.36",
    };

    protected bool IsMobileViewport => Page.ViewportSize?.Width <= 767;
}
