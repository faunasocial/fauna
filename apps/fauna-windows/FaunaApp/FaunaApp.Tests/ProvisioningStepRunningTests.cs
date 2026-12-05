using FaunaApp.Core.ViewModels;
using uniffi.fauna_provisioning;
using Xunit;

namespace FaunaApp.Tests;

/// <summary>
/// The provisioning page's running step paints the platform's indeterminate
/// activity indicator in its checkbox slot
/// (<c>docs/goal/behavior/onboarding-provisioning.md</c> § 6 *A running step
/// shows activity, never an attempt count*): the row's view model says so for
/// a Running step and for no other, and the status glyph stays the slot's text
/// either way, so drivers read the same.
/// </summary>
public class ProvisioningStepRunningTests
{
    private static StepSnapshot Step(StepStatus status, uint attempt = 1) => new(
        @kind: ProvisionStep.Domain,
        @status: status,
        @substep: null,
        @attempt: attempt,
        @maxAttempts: 3,
        @lastError: null,
        @skipReason: null,
        @startedAtMs: null,
        @finishedAtMs: null,
        @showsSubstep: false,
        @showsError: false);

    [Fact]
    public void A_running_step_paints_the_spinner()
    {
        var row = OnboardingViewModel.BuildStepItem(Step(StepStatus.Running, attempt: 2));

        Assert.True(row.IsRunning);
        Assert.False(string.IsNullOrEmpty(row.Glyph));
    }

    // The generated StepStatus is internal, so the theory takes its value.
    [Theory]
    [InlineData((int)StepStatus.Pending)]
    [InlineData((int)StepStatus.Skipped)]
    [InlineData((int)StepStatus.Succeeded)]
    [InlineData((int)StepStatus.Failed)]
    public void A_step_that_is_not_running_paints_its_glyph(int status)
    {
        var row = OnboardingViewModel.BuildStepItem(Step((StepStatus)status));

        Assert.False(row.IsRunning);
        Assert.False(string.IsNullOrEmpty(row.Glyph));
    }
}
