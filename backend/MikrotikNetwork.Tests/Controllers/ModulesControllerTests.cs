using Microsoft.AspNetCore.Mvc;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Logging.Abstractions;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Controllers;

public class ModulesControllerTests
{
    private static ModuleSettings NewSettings() =>
        new(new ServiceCollection().BuildServiceProvider().GetRequiredService<IServiceScopeFactory>(),
            NullLogger<ModuleSettings>.Instance);

    [Fact]
    public async Task GetModules_Defaults_AllEnabled()
    {
        var db = TestDbContextFactory.Create();
        var controller = new ModulesController(db, NewSettings(), MockHub.Create());

        var result = await controller.GetModules();

        var modules = Assert.IsAssignableFrom<IReadOnlyList<ModuleStateDto>>(Assert.IsType<OkObjectResult>(result.Result).Value);
        Assert.Equal(AppModules.All, modules.Select(m => m.Id));
        Assert.All(modules, m => Assert.True(m.Enabled));
    }

    [Fact]
    public async Task UpdateModules_PersistsAndUpdatesCachedState()
    {
        var db = TestDbContextFactory.Create();
        var settings = NewSettings();
        var controller = new ModulesController(db, settings, MockHub.Create());

        var result = await controller.UpdateModules(new ModulesUpdateDto(new() { [AppModules.Dns] = false, [AppModules.Map] = false }));

        var modules = Assert.IsAssignableFrom<IReadOnlyList<ModuleStateDto>>(Assert.IsType<OkObjectResult>(result.Result).Value);
        Assert.False(modules.Single(m => m.Id == AppModules.Dns).Enabled);
        Assert.False(modules.Single(m => m.Id == AppModules.Map).Enabled);
        Assert.True(modules.Single(m => m.Id == AppModules.Security).Enabled);
        Assert.False(settings.Current.Dns);
        Assert.False((await ModuleSettings.LoadAsync(db)).Map);

        await controller.UpdateModules(new ModulesUpdateDto(new() { [AppModules.Dns] = true }));
        Assert.True((await ModuleSettings.LoadAsync(db)).Dns);
        Assert.False((await ModuleSettings.LoadAsync(db)).Map);
    }

    [Fact]
    public async Task UpdateModules_UnknownModule_ReturnsBadRequest()
    {
        var db = TestDbContextFactory.Create();
        var controller = new ModulesController(db, NewSettings(), MockHub.Create());

        var result = await controller.UpdateModules(new ModulesUpdateDto(new() { ["dashboard"] = false }));

        var problem = Assert.IsType<ObjectResult>(result.Result);
        Assert.Equal(400, problem.StatusCode);
    }

    [Fact]
    public void ModuleState_SecurityOnly_ReadsConnectionTableButWritesNoHistory()
    {
        var state = new ModuleState(AppModules.All.Where(m => m != AppModules.Security).ToHashSet());

        Assert.True(state.NeedsConnectionTable);
        Assert.True(state.NeedsFlowDetails);
        Assert.True(state.NeedsRouterLogStream);
        Assert.False(state.WritesTrafficEntries);
        Assert.False(state.Topology);
    }

    [Fact]
    public void ModuleState_NothingNeedingFlows_SkipsConnectionTable()
    {
        var state = new ModuleState(new HashSet<string>
        {
            AppModules.Clients, AppModules.Traffic, AppModules.Connections, AppModules.Security,
            AppModules.Map, AppModules.Reports,
        });

        Assert.False(state.NeedsConnectionTable);
        Assert.False(state.NeedsFlowDetails);
        Assert.False(state.WritesTrafficEntries);
        Assert.True(state.Dns);
    }
}
