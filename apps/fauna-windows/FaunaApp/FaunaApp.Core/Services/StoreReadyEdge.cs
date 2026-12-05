using System.Threading;
using System.Threading.Tasks;

namespace FaunaApp.Core.Services;

/// <summary>
/// The store-ready edge on windows: the UniFFI <c>set_store_ready_listener</c>
/// handler fires once per account store installed in this process, and this counts
/// those firings (<c>mail-settings.md</c> § Errors &amp; edge cases, <i>Controls wait
/// for their reads</i>). Deliberately apart from <see cref="INestRpcClient.StoreChanged"/>,
/// whose watch seeds silently at the mount: this is the edge a read refused because
/// the store had not come up yet (<c>common.needs_nest</c>) waits on to read again.
///
/// <para>A GENERATION, not an event: a reader takes <see cref="Generation"/> BEFORE
/// its read and waits for it to move (<see cref="WhenAfterAsync"/>), so an edge landing
/// between the refusal and the wait is never lost — android's
/// <c>ApiClient.storeReadyGeneration</c>, the same shape.</para>
///
/// <para>Thread-safe: <see cref="Raise"/> runs on a Rust runtime thread. A waiter's
/// continuation never runs inline on that thread; one awaiting on the UI thread
/// resumes there through its captured context.</para>
/// </summary>
internal sealed class StoreReadyEdge
{
    private readonly object _gate = new();
    private long _generation;
    private TaskCompletionSource _next = NewNext();

    private static TaskCompletionSource NewNext() =>
        new(TaskCreationOptions.RunContinuationsAsynchronously);

    /// <summary>How many store-ready edges this process has seen.</summary>
    public long Generation
    {
        get { lock (_gate) return _generation; }
    }

    /// <summary>One store came up: count it and release every waiter.</summary>
    public void Raise()
    {
        TaskCompletionSource fired;
        lock (_gate)
        {
            _generation += 1;
            fired = _next;
            _next = NewNext();
        }
        fired.TrySetResult();
    }

    /// <summary>Completes once an edge newer than <paramref name="seen"/> (a
    /// <see cref="Generation"/> taken before the read) has landed — at once when one
    /// already has. <paramref name="cancel"/> ends the wait of a page that was left
    /// with an <see cref="System.OperationCanceledException"/>.</summary>
    public Task WhenAfterAsync(long seen, CancellationToken cancel)
    {
        Task next;
        lock (_gate)
        {
            if (_generation > seen) return Task.CompletedTask;
            next = _next.Task;
        }
        return next.WaitAsync(cancel);
    }
}
