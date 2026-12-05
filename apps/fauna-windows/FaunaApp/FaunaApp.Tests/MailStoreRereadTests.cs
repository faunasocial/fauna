using System;
using System.Threading;
using System.Threading.Tasks;
using FaunaApp.Core.Helpers;
using FaunaApp.Core.Services;
using FaunaApp.Core.ViewModels;
using uniffi.fauna_client_mail_settings;
using uniffi.fauna_ffi;
using Xunit;

namespace FaunaApp.Tests;

/// <summary>
/// The account-store edge's mail re-read on windows (<c>mail-settings.md</c>
/// § Errors &amp; edge cases, <i>Controls wait for their reads</i>): a first hydrate
/// refused because the account store had not come up yet (<c>common.needs_nest</c>)
/// is read again the moment it does, so waiting alone makes the enable toggle live —
/// never a second visit. Three pieces, each pinned here without the native runtime:
/// the UniFFI <c>set_store_ready_listener</c> edge as <see cref="StoreReadyEdge"/>
/// (the relay → a generation a reader takes BEFORE its read), the re-read decision
/// <see cref="MailStoreReread"/>, and the toggle's answer
/// <see cref="MailEnableToggle"/>, which the re-read makes live.
/// </summary>
public class MailStoreRereadTests
{
    /// <summary>A machine whose reads are refused until <see cref="StoreUp"/>.</summary>
    private sealed class FakeMachine
    {
        public bool StoreUp;
        public bool Read;
        public int Hydrates;

        public Task Hydrate()
        {
            Hydrates += 1;
            if (!StoreUp) throw new InvalidOperationException("common.needs_nest");
            Read = true;
            return Task.CompletedTask;
        }
    }

    // ── the re-read decision ───────────────────────────────────────────────

    [Fact]
    public async Task AFirstReadRefusedBeforeTheStoreCameUpIsReadAgainAtTheEdge()
    {
        var m = new FakeMachine();
        await Assert.ThrowsAsync<InvalidOperationException>(m.Hydrate);
        Assert.False(m.Read); // the mount's read was refused: still loading

        var edge = new TaskCompletionSource();
        var reread = MailStoreReread.RereadAtStoreReadyAsync(
            read: () => m.Read, storeReady: () => edge.Task, hydrate: m.Hydrate);
        Assert.False(reread.IsCompleted);
        Assert.Equal(1, m.Hydrates); // nothing reads before the store is up

        m.StoreUp = true;
        edge.SetResult();
        Assert.True(await reread);
        Assert.Equal(2, m.Hydrates);
        Assert.True(m.Read); // waiting alone made the read resolve
    }

    [Fact]
    public async Task AReadThatResolvedBeforeTheEdgeIsNotMadeTwice()
    {
        var m = new FakeMachine { StoreUp = true };
        await m.Hydrate();
        Assert.False(await MailStoreReread.RereadAtStoreReadyAsync(
            read: () => m.Read, storeReady: () => Task.CompletedTask, hydrate: m.Hydrate));
        Assert.Equal(1, m.Hydrates);

        var late = new FakeMachine();
        var edge = new TaskCompletionSource();
        var reread = MailStoreReread.RereadAtStoreReadyAsync(
            read: () => late.Read, storeReady: () => edge.Task, hydrate: late.Hydrate);
        late.StoreUp = true;
        await late.Hydrate(); // the page's own read landed first
        edge.SetResult();
        Assert.False(await reread); // the live snapshot decides at the edge
        Assert.Equal(1, late.Hydrates);
    }

    [Fact]
    public async Task AFailedReReadRidesTheSnapshotAndIsNotAFault()
    {
        var m = new FakeMachine(); // the store never comes up for this machine
        Assert.True(await MailStoreReread.RereadAtStoreReadyAsync(
            read: () => m.Read, storeReady: () => Task.CompletedTask, hydrate: m.Hydrate));
        Assert.Equal(1, m.Hydrates);
        Assert.False(m.Read);
    }

    [Fact]
    public async Task APageLeftWhileWaitingCancelsTheWaitAndReadsNothing()
    {
        var m = new FakeMachine();
        var edge = new StoreReadyEdge();
        using var left = new CancellationTokenSource();
        var reread = MailStoreReread.RereadAtStoreReadyAsync(
            read: () => m.Read,
            storeReady: () => edge.WhenAfterAsync(edge.Generation, left.Token),
            hydrate: m.Hydrate);

        left.Cancel();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => reread);
        Assert.Equal(0, m.Hydrates);
    }

    // ── the edge: the UniFFI face → a generation ───────────────────────────

    [Fact]
    public void TheRelayCountsEveryStoreReadyEdge()
    {
        var rpc = new NestRpcClient("https://nest.example", new MockCryptoService());
        Assert.Equal(0, rpc.StoreReady.Generation);

        // The Rust relay calls this on a runtime thread, once per installed store.
        FfiStoreReadyListener listener = new NestRpcClient.StoreReadyRelay(rpc);
        listener.StoreReady();
        listener.StoreReady();

        Assert.Equal(2, rpc.StoreReady.Generation);
    }

    [Fact]
    public async Task AnEdgeThatLandedBetweenTheRefusalAndTheWaitIsNeverLost()
    {
        var edge = new StoreReadyEdge();
        var seen = edge.Generation; // taken BEFORE the read
        edge.Raise(); // the store came up while the read was being refused

        var wait = edge.WhenAfterAsync(seen, CancellationToken.None);
        Assert.True(wait.IsCompletedSuccessfully);
        await wait;
    }

    [Fact]
    public async Task TheWaitHoldsUntilTheNextEdge()
    {
        var edge = new StoreReadyEdge();
        edge.Raise(); // an earlier account's store: not the one this read waits on
        var wait = edge.WhenAfterAsync(edge.Generation, CancellationToken.None);
        Assert.False(wait.IsCompleted);

        edge.Raise();
        await wait.WaitAsync(TimeSpan.FromSeconds(10));
        Assert.Equal(2, edge.Generation);
    }

    // ── the toggle the re-read makes live ──────────────────────────────────

    private static string Reason(string key)
        => Strings.Resolve(new uniffi.fauna_core.LocalizedText(key, new System.Collections.Generic.Dictionary<string, string>()));

    private static MailSettingsSnapshot Snapshot(bool read, bool enabled = false, bool unavailable = false) =>
        new(
            enabled: enabled,
            caldavEnabled: false,
            carddavEnabled: false,
            servesWebdavSet: false,
            credentialManagementReachable: enabled,
            servingEnabled: false,
            credentials: Array.Empty<MailCredentialSummary>(),
            pendingRotation: null,
            mua: new MuaInstructions("", 0, "", 0, "", 0, "", "", "", ""),
            status: new SettingsStatus.Idle(),
            error: null,
            mailUnavailableHere: unavailable,
            read: read);

    [Fact]
    public void TheToggleIsStillLoadingWhileTheMachineIsBuilt()
    {
        var paint = MailEnableToggle.Answer(snapshot: null, buildFailed: false);
        Assert.True(paint.Shown);
        Assert.False(paint.Enabled);
        Assert.Equal(Reason("common.still_loading"), paint.Reason);
    }

    [Fact]
    public void TheToggleOfANeverBuiltMachineSaysSoAndNeverLoadsForever()
    {
        var paint = MailEnableToggle.Answer(snapshot: null, buildFailed: true);
        Assert.True(paint.Shown);
        Assert.False(paint.Enabled);
        Assert.Equal(Reason("mail_settings.usable_unbuilt"), paint.Reason);
    }

    [Fact]
    public void TheToggleWaitsForTheFirstReadThenComesAlive()
    {
        var unread = MailEnableToggle.Answer(Snapshot(read: false), buildFailed: false);
        Assert.False(unread.IsPossible);
        Assert.Equal(Reason("common.still_loading"), unread.Reason);

        var read = MailEnableToggle.Answer(Snapshot(read: true), buildFailed: false);
        Assert.True(read.IsPossible);
        Assert.Null(read.Reason);
    }

    [Fact]
    public void ABoxThatCannotServeMailBlocksTheTurnOnButNeverTheTurnOff()
    {
        var off = MailEnableToggle.Answer(Snapshot(read: true, unavailable: true), buildFailed: false);
        Assert.False(off.IsPossible);
        Assert.Equal(Reason("mail_settings.unavailable_notice"), off.Reason);

        var on = MailEnableToggle.Answer(Snapshot(read: true, enabled: true, unavailable: true), buildFailed: false);
        Assert.True(on.IsPossible);
    }
}
