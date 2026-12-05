using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;

namespace FaunaApp.Helpers;

/// <summary>
/// The selectable-text rule's one decision on windows
/// (<c>docs/goal/ui/README.md</c> § Text the person reads can be copied):
/// every <see cref="TextBlock"/> the app shows is read text, selectable with
/// WinUI's own <see cref="TextBlock.IsTextSelectionEnabled"/>, unless it is a
/// control's caption. One decision where every TextBlock passes, as linux's
/// <c>read_text.rs</c> decides for every gtk label it maps — never a per-site
/// flag.
///
/// <para>Every TextBlock reaches it through <c>App.xaml</c>: the implicit
/// TextBlock style sets <see cref="DecideProperty"/>, and the four framework
/// typography styles the app names are re-declared there with the same
/// setter, so a TextBlock with a Style of its own passes too. A new TextBlock
/// style is <c>BasedOn</c> one of those, or sets the setter itself.</para>
///
/// <para>A caption is text inside something a click acts on: a button of any
/// kind (a check box, a radio button, a toggle, a hyperlink button, an
/// expander's header, and every card or row whose root is a Button — the
/// feed's <c>post-card</c> among them, so a click on a card always opens it and
/// no selection can start inside it: rule 3), a toggle switch, a combo box and
/// its items, a menu item, a navigation item, a tab, a selector-bar item, a
/// tree item, a list row whose click selects or activates it, a text input's
/// own header or placeholder, a picker or a slider, and a tooltip. An icon
/// glyph (a symbol-font TextBlock) is no text. A TextBlock whose
/// <c>IsTextSelectionEnabled</c> a page set itself keeps that value.</para>
///
/// <para>Rule 2 needs no code here: WinUI's dependency-property system skips a
/// <see cref="TextBlock.Text"/> set to the value it already holds, so a page
/// repainting unchanged text on an observer tick keeps a selection; a page that
/// rebuilds a TextBlock's <c>Inlines</c> on every tick does not, and sets them
/// only when the text changed.</para>
/// </summary>
public static class ReadText
{
    public static readonly DependencyProperty DecideProperty = DependencyProperty.RegisterAttached(
        "Decide", typeof(bool), typeof(ReadText), new PropertyMetadata(false, OnDecideChanged));

    public static bool GetDecide(DependencyObject element) => (bool)element.GetValue(DecideProperty);

    public static void SetDecide(DependencyObject element, bool value) => element.SetValue(DecideProperty, value);

    private static void OnDecideChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not TextBlock text)
        {
            return;
        }
        text.Loaded -= OnLoaded;
        if (e.NewValue is true)
        {
            text.Loaded += OnLoaded;
        }
    }

    private static void OnLoaded(object sender, RoutedEventArgs e)
    {
        var text = (TextBlock)sender;
        // A page that decided for itself keeps its decision; so does a
        // TextBlock this method already turned on (its local value).
        if (text.ReadLocalValue(TextBlock.IsTextSelectionEnabledProperty) != DependencyProperty.UnsetValue)
        {
            return;
        }
        if (IsIconGlyph(text) || IsCaption(text))
        {
            return;
        }
        text.IsTextSelectionEnabled = true;
    }

    private static bool IsIconGlyph(TextBlock text)
    {
        var family = text.FontFamily?.Source ?? "";
        return family.Contains("Icons", StringComparison.OrdinalIgnoreCase)
            || family.Contains("MDL2", StringComparison.OrdinalIgnoreCase)
            || family.Contains("Symbol", StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>Whether <paramref name="start"/> sits inside something a click
    /// acts on (the class comment's list). The walk ends at the page, or at the
    /// root of the popup it lives in (a flyout, a dialog).</summary>
    internal static bool IsCaption(DependencyObject start)
    {
        for (var node = VisualTreeHelper.GetParent(start); node is not null; node = VisualTreeHelper.GetParent(node))
        {
            switch (node)
            {
                case ButtonBase:
                case ToggleSwitch:
                case ComboBox:
                case ComboBoxItem:
                case MenuFlyoutItemBase:
                case MenuBarItem:
                case NavigationViewItemBase:
                case TabViewItem:
                case SelectorBarItem:
                case TreeViewItem:
                case BreadcrumbBarItem:
                case TextBox:
                case PasswordBox:
                case AutoSuggestBox:
                case NumberBox:
                case RichEditBox:
                case Slider:
                case RatingControl:
                case CalendarView:
                case CalendarDatePicker:
                case DatePicker:
                case TimePicker:
                case ToolTip:
                    return true;
                case SelectorItem row when RowActs(row):
                    return true;
                case Page:
                    return false;
            }
        }
        return false;
    }

    /// <summary>A list row is a caption when its click selects or activates
    /// it: its list selects, or raises ItemClick. A list that does neither
    /// shows content, and its rows' text is read text.</summary>
    private static bool RowActs(SelectorItem row)
    {
        return ItemsControl.ItemsControlFromItemContainer(row) switch
        {
            ListViewBase list => list.SelectionMode != ListViewSelectionMode.None || list.IsItemClickEnabled,
            FlipView => false,
            _ => true,
        };
    }
}
