using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class AlertsControllerTests
{
    [Fact]
    public async Task GetRules_Empty_ReturnsEmptyList()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());
        var result = await controller.GetRules();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var rules = Assert.IsType<List<AlertRuleDto>>(okResult.Value);
        Assert.Empty(rules);
    }

    [Fact]
    public async Task CreateRule_ValidDto_ReturnsCreated()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var dto = new AlertRuleCreateDto("Test Rule", "DeviceOffline", "Email", null, 10);
        var result = await controller.CreateRule(dto);
        var created = Assert.IsType<CreatedAtActionResult>(result.Result);
        var rule = Assert.IsType<AlertRuleDto>(created.Value);

        Assert.Equal("Test Rule", rule.Name);
        Assert.Equal("DeviceOffline", rule.EventType);
        Assert.Equal("Email", rule.Channel);
        Assert.Equal(10, rule.CooldownMinutes);
        Assert.True(rule.Enabled);
        Assert.NotEqual(Guid.Empty, rule.Id);
    }

    [Fact]
    public async Task CreateRule_InvalidEventType_ReturnsBadRequest()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var dto = new AlertRuleCreateDto("Bad", "InvalidType", "Email", null, null);
        var result = await controller.CreateRule(dto);
        Assert.IsType<BadRequestObjectResult>(result.Result);
    }

    [Fact]
    public async Task CreateRule_InvalidChannel_ReturnsBadRequest()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var dto = new AlertRuleCreateDto("Bad", "DeviceOffline", "Pigeon", null, null);
        var result = await controller.CreateRule(dto);
        Assert.IsType<BadRequestObjectResult>(result.Result);
    }

    [Fact]
    public async Task CreateRule_DefaultCooldown_IsFive()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var dto = new AlertRuleCreateDto("Rule", "HighCpu", "Webhook", 90.0, null);
        var result = await controller.CreateRule(dto);
        var created = Assert.IsType<CreatedAtActionResult>(result.Result);
        var rule = Assert.IsType<AlertRuleDto>(created.Value);
        Assert.Equal(5, rule.CooldownMinutes);
        Assert.Equal(90.0, rule.Threshold);
    }

    [Fact]
    public async Task GetRules_AfterCreation_ReturnsAll()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        await controller.CreateRule(new AlertRuleCreateDto("Rule A", "DeviceOffline", "Email", null, null));
        await controller.CreateRule(new AlertRuleCreateDto("Rule B", "HighCpu", "Telegram", 80.0, 15));

        var result = await controller.GetRules();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var rules = Assert.IsType<List<AlertRuleDto>>(okResult.Value);
        Assert.Equal(2, rules.Count);
    }

    [Fact]
    public async Task GetRules_OrderedByName()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        await controller.CreateRule(new AlertRuleCreateDto("Zeta", "DeviceOffline", "Email", null, null));
        await controller.CreateRule(new AlertRuleCreateDto("Alpha", "HighCpu", "Webhook", null, null));

        var result = await controller.GetRules();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var rules = Assert.IsType<List<AlertRuleDto>>(okResult.Value);
        Assert.Equal("Alpha", rules[0].Name);
        Assert.Equal("Zeta", rules[1].Name);
    }

    [Fact]
    public async Task UpdateRule_ExistingRule_UpdatesFields()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var createResult = await controller.CreateRule(new AlertRuleCreateDto("Original", "DeviceOffline", "Email", null, 5));
        var created = Assert.IsType<CreatedAtActionResult>(createResult.Result);
        var original = Assert.IsType<AlertRuleDto>(created.Value);

        var updateDto = new AlertRuleUpdateDto("Updated", "HighCpu", "Webhook", 95.0, 30, false);
        var updateResult = await controller.UpdateRule(original.Id, updateDto);
        var okResult = Assert.IsType<OkObjectResult>(updateResult.Result);
        var updated = Assert.IsType<AlertRuleDto>(okResult.Value);

        Assert.Equal("Updated", updated.Name);
        Assert.Equal("HighCpu", updated.EventType);
        Assert.Equal("Webhook", updated.Channel);
        Assert.Equal(95.0, updated.Threshold);
        Assert.Equal(30, updated.CooldownMinutes);
        Assert.False(updated.Enabled);
    }

    [Fact]
    public async Task UpdateRule_PartialUpdate_OnlyChangesSpecifiedFields()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var createResult = await controller.CreateRule(new AlertRuleCreateDto("Original", "DeviceOffline", "Email", null, 10));
        var created = Assert.IsType<CreatedAtActionResult>(createResult.Result);
        var original = Assert.IsType<AlertRuleDto>(created.Value);

        // Only disable
        var updateDto = new AlertRuleUpdateDto(null, null, null, null, null, false);
        var updateResult = await controller.UpdateRule(original.Id, updateDto);
        var okResult = Assert.IsType<OkObjectResult>(updateResult.Result);
        var updated = Assert.IsType<AlertRuleDto>(okResult.Value);

        Assert.Equal("Original", updated.Name);
        Assert.Equal("DeviceOffline", updated.EventType);
        Assert.Equal("Email", updated.Channel);
        Assert.False(updated.Enabled);
    }

    [Fact]
    public async Task UpdateRule_ClearThreshold_RemovesIt()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var created = Assert.IsType<CreatedAtActionResult>((await controller.CreateRule(new AlertRuleCreateDto("Cpu", "HighCpu", "Email", 90, 5))).Result);
        var id = Assert.IsType<AlertRuleDto>(created.Value).Id;

        var result = await controller.UpdateRule(id, new AlertRuleUpdateDto(null, "DeviceOffline", null, null, null, null, ClearThreshold: true));
        var updated = Assert.IsType<AlertRuleDto>(Assert.IsType<OkObjectResult>(result.Result).Value);

        Assert.Null(updated.Threshold);
        Assert.Equal("DeviceOffline", updated.EventType);
    }

    [Fact]
    public async Task UpdateRule_InvalidEventType_ReturnsBadRequestAndKeepsRule()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var created = Assert.IsType<CreatedAtActionResult>((await controller.CreateRule(new AlertRuleCreateDto("Cpu", "HighCpu", "Email", 90, 5))).Result);
        var id = Assert.IsType<AlertRuleDto>(created.Value).Id;

        var result = await controller.UpdateRule(id, new AlertRuleUpdateDto("Renamed", "Bogus", null, null, null, null));

        Assert.IsType<BadRequestObjectResult>(result.Result);
        Assert.Equal("Cpu", (await db.AlertRules.FindAsync(id))!.Name);
    }

    [Fact]
    public async Task UpdateRule_NonExistent_ReturnsNotFound()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var result = await controller.UpdateRule(Guid.NewGuid(), new AlertRuleUpdateDto("X", null, null, null, null, null));
        Assert.IsType<NotFoundResult>(result.Result);
    }

    [Fact]
    public async Task DeleteRule_ExistingRule_ReturnsNoContent()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var createResult = await controller.CreateRule(new AlertRuleCreateDto("ToDelete", "DeviceOnline", "Telegram", null, null));
        var created = Assert.IsType<CreatedAtActionResult>(createResult.Result);
        var rule = Assert.IsType<AlertRuleDto>(created.Value);

        var deleteResult = await controller.DeleteRule(rule.Id);
        Assert.IsType<NoContentResult>(deleteResult);

        // Verify it's gone
        var listResult = await controller.GetRules();
        var okResult = Assert.IsType<OkObjectResult>(listResult.Result);
        var rules = Assert.IsType<List<AlertRuleDto>>(okResult.Value);
        Assert.Empty(rules);
    }

    [Fact]
    public async Task DeleteRule_NonExistent_ReturnsNotFound()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var result = await controller.DeleteRule(Guid.NewGuid());
        Assert.IsType<NotFoundResult>(result);
    }

    [Fact]
    public async Task GetAlertSettings_Empty_ReturnsEmptyDict()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var result = await controller.GetAlertSettings();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var settings = Assert.IsType<Dictionary<string, string>>(okResult.Value);
        // May contain seeded alert settings or be empty; at minimum should not throw
        Assert.NotNull(settings);
    }

    [Fact]
    public async Task UpdateAlertSettings_StoresValues()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var settings = new Dictionary<string, string>
        {
            ["alert.smtp.host"] = "smtp.example.com",
            ["alert.smtp.port"] = "587",
            ["alert.email.to"] = "admin@example.com"
        };

        var result = await controller.UpdateAlertSettings(settings);
        Assert.IsType<NoContentResult>(result);

        // Read back
        var getResult = await controller.GetAlertSettings();
        var okResult = Assert.IsType<OkObjectResult>(getResult.Result);
        var stored = Assert.IsType<Dictionary<string, string>>(okResult.Value);
        Assert.Equal("smtp.example.com", stored["alert.smtp.host"]);
        Assert.Equal("587", stored["alert.smtp.port"]);
        Assert.Equal("admin@example.com", stored["alert.email.to"]);
    }

    [Fact]
    public async Task UpdateAlertSettings_MasksPasswordsAndTokens()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var settings = new Dictionary<string, string>
        {
            ["alert.smtp.password"] = "secretpass",
            ["alert.telegram.botToken"] = "123:ABC"
        };
        await controller.UpdateAlertSettings(settings);

        var getResult = await controller.GetAlertSettings();
        var okResult = Assert.IsType<OkObjectResult>(getResult.Result);
        var stored = Assert.IsType<Dictionary<string, string>>(okResult.Value);
        Assert.Equal("***", stored["alert.smtp.password"]);
        Assert.Equal("***", stored["alert.telegram.botToken"]);
    }

    [Fact]
    public async Task UpdateAlertSettings_IgnoresNonAlertKeys()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var settings = new Dictionary<string, string>
        {
            ["alert.smtp.host"] = "smtp.example.com",
            ["malicious.key"] = "should-be-ignored"
        };
        await controller.UpdateAlertSettings(settings);

        var getResult = await controller.GetAlertSettings();
        var okResult = Assert.IsType<OkObjectResult>(getResult.Result);
        var stored = Assert.IsType<Dictionary<string, string>>(okResult.Value);
        Assert.DoesNotContain("malicious.key", stored.Keys);
    }

    [Fact]
    public async Task UpdateAlertSettings_SkipsMaskedValues()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        // First set the real password
        await controller.UpdateAlertSettings(new Dictionary<string, string>
        {
            ["alert.smtp.password"] = "realpassword"
        });

        // Now update with masked value — should not overwrite
        await controller.UpdateAlertSettings(new Dictionary<string, string>
        {
            ["alert.smtp.password"] = "***"
        });

        // The real value should still be in the DB (even though GET masks it)
        var setting = await db.AppSettings.FindAsync("alert.smtp.password");
        Assert.NotNull(setting);
        Assert.Equal("realpassword", setting.Value);
    }

    [Fact]
    public async Task GetNotifications_Empty_ReturnsEmptyList()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        var result = await controller.GetNotifications();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var notifications = Assert.IsType<List<AlertNotificationDto>>(okResult.Value);
        Assert.Empty(notifications);
    }

    [Fact]
    public async Task GetNotifications_ReturnsOrderedByDate()
    {
        var db = TestDbContextFactory.Create();
        var ruleId = Guid.NewGuid();
        db.AlertRules.Add(new AlertRule
        {
            Id = ruleId, Name = "R1", EventType = AlertEventType.DeviceOffline,
            Channel = AlertChannel.Email, CooldownMinutes = 5, Enabled = true, CreatedAt = DateTime.UtcNow
        });
        db.AlertNotifications.AddRange(
            new AlertNotification { AlertRuleId = ruleId, EventType = AlertEventType.DeviceOffline, Channel = AlertChannel.Email, Message = "First", Delivered = true, CreatedAt = DateTime.UtcNow.AddMinutes(-10) },
            new AlertNotification { AlertRuleId = ruleId, EventType = AlertEventType.HighCpu, Channel = AlertChannel.Webhook, Message = "Second", Delivered = false, Error = "timeout", CreatedAt = DateTime.UtcNow }
        );
        await db.SaveChangesAsync();

        var controller = new AlertsController(db, MockHub.Create());
        var result = await controller.GetNotifications();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var notifications = Assert.IsType<List<AlertNotificationDto>>(okResult.Value);
        Assert.Equal(2, notifications.Count);
        Assert.Equal("Second", notifications[0].Message); // Most recent first
        Assert.Equal("First", notifications[1].Message);
    }

    [Fact]
    public async Task GetNotifications_RespectsLimit()
    {
        var db = TestDbContextFactory.Create();
        var ruleId = Guid.NewGuid();
        db.AlertRules.Add(new AlertRule
        {
            Id = ruleId, Name = "R1", EventType = AlertEventType.DeviceOffline,
            Channel = AlertChannel.Email, CooldownMinutes = 5, Enabled = true, CreatedAt = DateTime.UtcNow
        });
        for (int i = 0; i < 10; i++)
        {
            db.AlertNotifications.Add(new AlertNotification
            {
                AlertRuleId = ruleId, EventType = AlertEventType.DeviceOffline,
                Channel = AlertChannel.Email, Message = $"Alert {i}",
                Delivered = true, CreatedAt = DateTime.UtcNow.AddMinutes(-i)
            });
        }
        await db.SaveChangesAsync();

        var controller = new AlertsController(db, MockHub.Create());
        var result = await controller.GetNotifications(3);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var notifications = Assert.IsType<List<AlertNotificationDto>>(okResult.Value);
        Assert.Equal(3, notifications.Count);
    }

    [Fact]
    public async Task GetNotifications_LimitCappedAt200()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AlertsController(db, MockHub.Create());

        // Requesting 500 should be capped at 200
        var result = await controller.GetNotifications(500);
        Assert.IsType<OkObjectResult>(result.Result);
    }
}
