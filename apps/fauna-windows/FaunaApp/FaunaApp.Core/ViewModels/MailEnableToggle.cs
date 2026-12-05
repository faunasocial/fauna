using FaunaApp.Core.Helpers;
using uniffi.fauna_client_mail_settings;
using uniffi.fauna_ffi;

namespace FaunaApp.Core.ViewModels;

/// <summary>
/// <c>mail-settings-enabled-toggle</c>'s answer on windows (<c>mail-settings.md</c>
/// § Errors &amp; edge cases, <i>Controls wait for their reads</i>; <c>ui/README.md</c>
/// § Offer only what is possible, rules 5–7). Paints from the shared
/// <c>mail_settings_enable_toggle_possibility</c> over the machine's snapshot — blocked
/// <i>still loading</i> until the first hydrate resolves, so the enable form never
/// opens on the never-read "off", then blocked with the unavailable notice for a
/// turn-on on a box that cannot serve mail — and the toggle's action asks the same
/// answer before it runs. Before the machine exists its read has not started (the
/// shared <c>read_possibility(Pending)</c>); a machine whose build failed answers the
/// shared <c>mail_usable_unbuilt</c>, never a "still loading" that would never end
/// (FaunaKit's <c>MailSettingsVM.enableAnswer</c>, the same three arms).
/// </summary>
internal static class MailEnableToggle
{
    internal static PossibilityPaint Answer(MailSettingsSnapshot? snapshot, bool buildFailed) =>
        PossibilityPaint.Of(snapshot switch
        {
            not null => FaunaClientMailSettingsMethods.MailSettingsEnableTogglePossibility(snapshot),
            null when buildFailed => FaunaClientMailSettingsMethods.MailUsableUnbuilt(),
            null => FaunaFfiMethods.ReadPossibility(uniffi.fauna_core.ReadState.Pending),
        });
}
