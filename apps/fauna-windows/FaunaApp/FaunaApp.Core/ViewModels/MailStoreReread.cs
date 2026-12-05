using System;
using System.Threading.Tasks;

namespace FaunaApp.Core.ViewModels;

/// <summary>
/// The account-store edge's mail re-read (<c>mail-settings.md</c> § Errors &amp; edge
/// cases, <i>Controls wait for their reads</i>): a first hydrate refused because the
/// account store had not come up yet (<c>common.needs_nest</c>) is read again the
/// moment it does, so waiting alone makes the enable toggle live — never a second
/// visit. <c>MailSettingsPanel</c> (the Mail &amp; Calendar page, its healing hydrate)
/// calls it with <see cref="Services.StoreReadyEdge.WhenAfterAsync"/> — the UniFFI
/// <c>set_store_ready_listener</c> edge — as <c>storeReady</c>. Its twins: android's
/// <c>rereadAtStoreReady</c>, FaunaKit's <c>MailSettingsVM.rereadIfUnread</c>, tui's
/// <c>App::store_ready_page_ops</c>, linux's <c>DataMessage::AccountStoreReady</c>.
///
/// <para>The edge decides when; the machine's LIVE snapshot (<c>read</c>) decides
/// whether, so a read that resolved meanwhile is never made twice. A failed re-read
/// rides the machine's snapshot, as the visit's own does. FFI-free — the sealed
/// UniFFI <c>MailSettingsMachine</c> is reached only through the delegates — so a unit
/// test drives it with fakes.</para>
/// </summary>
internal static class MailStoreReread
{
    /// <summary>Wait for the store-ready edge while <paramref name="read"/> answers
    /// false, then hydrate once if it still does. Returns whether it read. A cancelled
    /// <paramref name="storeReady"/> (the page was left) propagates and reads nothing;
    /// any other fault of the re-read itself is the snapshot's to show.</summary>
    internal static async Task<bool> RereadAtStoreReadyAsync(
        Func<bool> read,
        Func<Task> storeReady,
        Func<Task> hydrate)
    {
        if (read()) return false;
        await storeReady();
        if (read()) return false;
        try
        {
            await hydrate();
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            // Surfaced through the machine's snapshot.error, which the caller paints.
        }
        return true;
    }
}
