using FaunaApp.Core.ViewModels;
using uniffi.fauna_onboarding_machine;
using Xunit;
using Possibility = uniffi.fauna_core.Possibility;

namespace FaunaApp.Tests;

/// <summary>
/// <c>docs/goal/ui/README.md</c> § Offer only what is possible, rules 2 and 6 — the
/// windows leg of the onboarding credential buttons tui led
/// (<c>apps/fauna-tui/src/wizard/{dns_config,vps_config,nest_retire,mod}.rs</c>).
/// Each button is painted through <c>PossibilityPaint</c> from the shared machine's
/// reasoned answer the view model hands the view, never a bool; these pin, over the
/// real shared machines (the native <c>fauna_ffi</c> dll) and no nest, a blocked
/// state — with the reason key the view paints beside the button — and a possible
/// state for every button the windows views read: <c>dns-verify-button</c>,
/// <c>vps-verify-button</c>, the DNS and VPS forms' <c>hosted-auth</c> sign-in, and
/// nest_retire's <c>vps-verify-button</c> and sign-in. (Windows has no
/// choose-providers page, so <c>provider-connect-button</c> has nothing to paint
/// here.) The retire view model's forwarding of these answers is pinned in
/// <see cref="NestRetireViewModelTests"/>.
/// </summary>
public class OnboardingCredentialPossibilityTests
{
    private sealed class NoopObserver : OnboardingObserver
    {
        public void OnChanged() { }
    }

    private static OnboardingViewModel NewVm() => new(new NoopObserver(), new FakeAccountRegistry());

    private static string? ReasonKey(Possibility answer)
        => answer is Possibility.Blocked blocked ? blocked.@reason.@key : null;

    // ── dns-verify-button / vps-verify-button ──────────────────────────────

    [Fact]
    public void DnsVerify_NamesTheProvider_ThenTheFields_ThenIsPossible()
    {
        var vm = NewVm();
        Assert.Equal("onboarding.dns_config.status_pick_provider", ReasonKey(vm.VerifyDnsAnswer));

        vm.SelectDnsProvider("cloudflare");
        Assert.Equal("provisioning.fill_required_fields", ReasonKey(vm.VerifyDnsAnswer));

        vm.SetDnsCred("api-token", "filled");
        Assert.IsType<Possibility.Possible>(vm.VerifyDnsAnswer);
    }

    [Fact]
    public void VpsVerify_NamesTheProvider_ThenTheFields_ThenIsPossible()
    {
        var vm = NewVm();
        Assert.Equal("onboarding.vps_config.status_pick_provider", ReasonKey(vm.VerifyVpsAnswer));

        vm.SelectVpsProvider("hetzner");
        Assert.Equal("provisioning.fill_required_fields", ReasonKey(vm.VerifyVpsAnswer));

        vm.SetVpsCred("api-token", "filled");
        Assert.IsType<Possibility.Possible>(vm.VerifyVpsAnswer);
    }

    // ── the DNS / VPS forms' hosted-auth sign-in (GenericProviderForm) ─────

    [Fact]
    public void DnsFormHostedAuth_WaitsForTheProviderAddress()
    {
        var vm = NewVm();
        vm.SelectDnsProvider("bundled");
        Assert.Equal("provisioning.hosted_auth.base_url_first", ReasonKey(vm.HostedAuthAnswerDns("api-token")));

        vm.SetDnsCred("base-url", "https://provider.example");
        Assert.IsType<Possibility.Possible>(vm.HostedAuthAnswerDns("api-token"));
    }

    [Fact]
    public void VpsFormHostedAuth_WaitsForTheProviderAddress()
    {
        var vm = NewVm();
        vm.SelectVpsProvider("bundled");
        Assert.Equal("provisioning.hosted_auth.base_url_first", ReasonKey(vm.HostedAuthAnswerVps("api-token")));

        vm.SetVpsCred("base-url", "https://provider.example");
        Assert.IsType<Possibility.Possible>(vm.HostedAuthAnswerVps("api-token"));
    }

    // ── nest_retire: vps-verify-button and its sign-in ─────────────────────

    private static NestRetireMachine Retire()
        => new(System.Array.Empty<string>(), null, System.Array.Empty<string>(),
            System.Array.Empty<string>(), null, null);

    /// <summary>The machine's answer alone decides, its phase and inputs checks
    /// included — the page carries no listing test beside it.</summary>
    [Fact]
    public void RetireVerify_NamesWhatRevivesIt_ThenIsPossible()
    {
        using var m = Retire();
        Assert.Equal("onboarding.vps_config.status_pick_provider", ReasonKey(m.VerifyPossibility()));

        m.SelectProvider("hetzner");
        Assert.Equal("provisioning.fill_required_fields", ReasonKey(m.VerifyPossibility()));

        m.SetCredentialField("api-token", "tok");
        m.ExpectAppInputs();
        Assert.Equal("common.still_loading", ReasonKey(m.VerifyPossibility()));

        m.AppInputsLanded();
        Assert.IsType<Possibility.Possible>(m.VerifyPossibility());
    }

    [Fact]
    public void RetireHostedAuth_WaitsForTheProviderAddress()
    {
        using var m = Retire();
        m.SelectProvider("bundled");
        Assert.Equal("provisioning.hosted_auth.base_url_first", ReasonKey(m.HostedAuthPossibility("api-token")));

        m.SetCredentialField("base-url", "https://provider.example");
        Assert.IsType<Possibility.Possible>(m.HostedAuthPossibility("api-token"));
    }
}
