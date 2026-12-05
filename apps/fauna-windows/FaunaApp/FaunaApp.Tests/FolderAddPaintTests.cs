using System.Collections.Generic;
using FaunaApp.Core;
using FaunaApp.Core.Helpers;
using FaunaApp.Core.Services;
using uniffi.fauna_core;
using Xunit;

namespace FaunaApp.Tests;

/// <summary>
/// <c>folder-add-button</c> on the Folders page waits on the devices machine
/// the page builds (<c>docs/goal/ui/README.md</c> § Offer only what is
/// possible, rules 2, 5 and 7; <c>ui/folders.md</c>: the button opens the
/// wizard through <c>DevicesMachine::open_wizard</c>). The shared read answer
/// (<c>read_possibility</c>) over the build's state paints it — tui's
/// <c>folder_add_possibility</c> on windows: blocked with the still-loading
/// reason while the build runs, with the load-failed reason when it failed,
/// possible once the page holds the machine. The page repeats the painted
/// reason on its error-message for a press that slips through.
/// </summary>
public class FolderAddPaintTests
{
    private static string Reason(string key)
        => Strings.Resolve(new LocalizedText(key, new Dictionary<string, string>()));

    [Fact]
    public void While_the_machine_is_being_built_the_button_is_blocked_with_the_still_loading_reason()
    {
        var paint = DevicesMachineHost.FolderAddPaint(ReadState.Pending);

        Assert.True(paint.Shown);
        Assert.False(paint.Enabled);
        Assert.False(paint.IsPossible);
        Assert.Equal(Reason("common.still_loading"), paint.Reason);
        Assert.False(string.IsNullOrEmpty(paint.Reason));
    }

    [Fact]
    public void When_the_build_failed_the_button_says_the_load_failed()
    {
        var paint = DevicesMachineHost.FolderAddPaint(ReadState.Failed);

        Assert.False(paint.IsPossible);
        Assert.Equal(Reason("common.load_failed"), paint.Reason);
        Assert.NotEqual(Reason("common.still_loading"), paint.Reason);
    }

    [Fact]
    public void Once_the_machine_is_built_the_button_is_possible()
    {
        var paint = DevicesMachineHost.FolderAddPaint(ReadState.Resolved);

        Assert.True(paint.IsPossible);
        Assert.Null(paint.Reason);
    }

    [Theory]
    [InlineData((int)ReadState.Pending)]
    [InlineData((int)ReadState.Failed)]
    [InlineData((int)ReadState.Resolved)]
    public void The_answer_is_the_shared_read_answer(int state)
    {
        var read = (ReadState)state;
        Assert.Equal(
            PossibilityPaint.Of(uniffi.fauna_ffi.FaunaFfiMethods.ReadPossibility(read)),
            DevicesMachineHost.FolderAddPaint(read));
    }
}
