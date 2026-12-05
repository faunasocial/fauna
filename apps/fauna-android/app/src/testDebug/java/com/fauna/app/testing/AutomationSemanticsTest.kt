package com.fauna.app.testing

import com.fauna.app.ui.util.AutomationAttributePack
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Pins the androidTest bridge's read vocabulary ([AutomationSemantics]) — the
 * part of `/element/attr`, `/element/text` and `/element/select` that does
 * not need a device. Every literal here is a cross-app contract some test
 * asserts on (`"true"`/`"false"` off an unmarked toggle, the painted token
 * winning over the native state, the Spinner rule for a select's anchor).
 */
class AutomationSemanticsTest {

    private fun node(
        resourceName: String? = "some-id",
        text: String? = null,
        stateDescription: String? = null,
        className: String? = "android.view.View",
        isCheckable: Boolean = false,
        isChecked: Boolean = false,
        isEnabled: Boolean = true,
        isClickable: Boolean = false,
        isEditable: Boolean = false,
    ) = NodeFacts(
        resourceName = resourceName,
        text = text,
        stateDescription = stateDescription,
        className = className,
        isCheckable = isCheckable,
        isChecked = isChecked,
        isEnabled = isEnabled,
        isClickable = isClickable,
        isEditable = isEditable,
    )

    // ── attr ────────────────────────────────────────────────────────────

    @Test
    fun unmarkedCheckboxAnswersStateAndCheckedAsTrueFalseLiterals() {
        val box = node(className = "android.widget.CheckBox", isCheckable = true, isChecked = true)
        assertEquals("true", AutomationSemantics.attrValue(box, "state"))
        assertEquals("true", AutomationSemantics.attrValue(box, "checked"))
        val off = box.copy(isChecked = false)
        assertEquals("false", AutomationSemantics.attrValue(off, "state"))
        assertEquals("false", AutomationSemantics.attrValue(off, "checked"))
    }

    @Test
    fun paintedStateDescriptionWinsOverTheNativeCheckedState() {
        // `MailExportScreen`'s mailbox boxes paint `on`/`off` themselves; the
        // native `true`/`false` must not shadow what the element chose to say.
        val box = node(stateDescription = "on", isCheckable = true, isChecked = false)
        assertEquals("on", AutomationSemantics.attrValue(box, "state"))
        assertEquals("on", AutomationSemantics.attrValue(box, "checked"))
    }

    @Test
    fun selectedIsTheNodesLiveSelectedStateAsTrueFalseLiterals() {
        // `dm-message-timestamp` sets `semantics { selected = … }` on every
        // message, so `selected_message_index()` can tell "not selected" ("false")
        // from "no such attribute" (null).
        assertEquals("true", AutomationSemantics.attrValue(node().copy(isSelected = true), "selected"))
        assertEquals("false", AutomationSemantics.attrValue(node(), "selected"))
        // An explicitly painted value still wins, as for `state`.
        assertEquals(
            "painted",
            AutomationSemantics.attrValue(node(stateDescription = "painted").copy(isSelected = true), "selected"),
        )
    }

    @Test
    fun frameIsTheNodesGeometryNeverAPaintedValue() {
        // The day-timeline measurement reads `frame` as `"x,y,w,h"`; a painted
        // `stateDescription` must not answer for it.
        val block = node(stateDescription = "painted").copy(frame = AutomationSemantics.frameOf(10, 20, 300, 60))
        assertEquals("10,20,300,60", AutomationSemantics.attrValue(block, "frame"))
        assertNull(AutomationSemantics.attrValue(node(stateDescription = "painted"), "frame"))
    }

    @Test
    fun aNonToggleWithNothingPaintedHasNoState() {
        assertNull(AutomationSemantics.attrValue(node(text = "hello"), "state"))
        assertNull(AutomationSemantics.attrValue(node(text = "hello"), "class"))
    }

    @Test
    fun anyOtherNameReadsThePaintedToken() {
        // The room class / role / a copy button's `copied` — one carrier.
        val painted = node(stateDescription = "invite")
        assertEquals("invite", AutomationSemantics.attrValue(painted, "class"))
        assertEquals("invite", AutomationSemantics.attrValue(painted, "copied"))
        // An EMPTY paint is absence, not the empty string.
        assertNull(AutomationSemantics.attrValue(node(stateDescription = ""), "class"))
    }

    @Test
    fun enabledAndDisabledAreEachOthersInverse() {
        val on = node(isEnabled = true)
        assertEquals("true", AutomationSemantics.attrValue(on, "enabled"))
        assertEquals("false", AutomationSemantics.attrValue(on, "disabled"))
        val off = node(isEnabled = false)
        assertEquals("false", AutomationSemantics.attrValue(off, "enabled"))
        assertEquals("true", AutomationSemantics.attrValue(off, "disabled"))
    }

    @Test
    fun textAttrIsTheNodeText() {
        assertEquals("hello", AutomationSemantics.attrValue(node(text = "hello"), "text"))
    }

    // ── several attributes on one node (the packed carrier) ─────────────

    @Test
    fun aPackedNodeAnswersEachKeyAndNothingElse() {
        // The queue row's `content-label-badge`: `confidence` and `action`
        // (moderation.md § Element IDs → *Queue row facts*).
        val badge = node(stateDescription = AutomationAttributePack.pack("confidence" to "87%", "action" to "Hidden"))
        assertEquals("confidence=87%25;action=Hidden", badge.stateDescription)
        assertEquals("87%", AutomationSemantics.attrValue(badge, "confidence"))
        assertEquals("Hidden", AutomationSemantics.attrValue(badge, "action"))
        // A key the pack does not name is not set — never the whole pack.
        assertNull(AutomationSemantics.attrValue(badge, "class"))
        assertNull(AutomationSemantics.attrValue(badge, "state"))
        // A local detection carries no action: an EMPTY value is not set.
        val local = node(stateDescription = AutomationAttributePack.pack("confidence" to "87%", "action" to ""))
        assertEquals("87%", AutomationSemantics.attrValue(local, "confidence"))
        assertNull(AutomationSemantics.attrValue(local, "action"))
    }

    @Test
    fun aPackedValueRoundTripsItsEscapes() {
        // windows' PackedAttr grammar: `%` → `%25`, `;` → `%3B`, and a literal
        // "%3B" in a value must come back as itself, not as `;`.
        val packed = AutomationAttributePack.pack("a" to "x;y", "b" to "50%", "c" to "%3B", "d" to "k=v")
        val node = node(stateDescription = packed)
        assertEquals("x;y", AutomationSemantics.attrValue(node, "a"))
        assertEquals("50%", AutomationSemantics.attrValue(node, "b"))
        assertEquals("%3B", AutomationSemantics.attrValue(node, "c"))
        assertEquals("k=v", AutomationSemantics.attrValue(node, "d"))
    }

    @Test
    fun aBareValueIsNeverReadAsAPack() {
        // One pair is not a pack (one value needs no packing) — so an id
        // ending in base64 `=` keeps answering verbatim; neither is anything
        // whose key is not lowercase kebab.
        for (bare in listOf("abc=", "key=value", "Hidden; then shown", "A=1;B=2", "invite")) {
            assertNull(bare, AutomationSemantics.packedValue(bare, "key"))
            assertEquals(bare, AutomationSemantics.attrValue(node(stateDescription = bare), "kind"))
        }
    }

    @Test(expected = IllegalArgumentException::class)
    fun aPackOfOnePairIsRefused() {
        AutomationAttributePack.pack("confidence" to "87%")
    }

    // ── a picker's option set ───────────────────────────────────────────

    @Test
    fun optionsOffAnyNodeIsNullNeverItsPaintedToken() {
        // A TokenSelect anchor paints its SELECTED token; that is not its
        // option set (the bridge reads the opened menu for a select).
        val anchor = node(stateDescription = "automatic", className = AutomationSemantics.SPINNER_CLASS)
        assertNull(AutomationSemantics.attrValue(anchor, "options"))
        assertNull(AutomationSemantics.attrValue(node(text = "hello"), "options"))
    }

    @Test
    fun optionsListsEveryPaintedOptionInOrderAndEmptyIsNotNull() {
        // linux's `options` unit test, the same wire shape.
        assertEquals("""["Automatic","This device"]""", AutomationSemantics.optionsJson(listOf("Automatic", "This device")))
        assertEquals("[]", AutomationSemantics.optionsJson(emptyList()))
        assertEquals("""["a\"b\\c\u000a"]""", AutomationSemantics.optionsJson(listOf("a\"b\\c\n")))
    }

    @Test
    fun aMenuAnchorIsATokenSelectOrAReadOnlyTextField() {
        // A `TokenSelect` anchor (`Role.DropdownList`).
        assertTrue(AutomationSemantics.isMenuAnchor(node(className = AutomationSemantics.SPINNER_CLASS)))
        // An `ExposedDropdownMenuBox` anchor: a READ-ONLY text field under
        // `menuAnchor()` — the admin guardian / apex / DNS pickers.
        val field = node(text = "None", className = AutomationSemantics.EDIT_TEXT_CLASS, isClickable = true)
        assertTrue(AutomationSemantics.isMenuAnchor(field))
        // An editable text field is a text field, never a picker: its
        // `options` stay `null` rather than a menu read that paints nothing.
        assertFalse(AutomationSemantics.isMenuAnchor(field.copy(isEditable = true)))
        assertFalse(AutomationSemantics.isMenuAnchor(node(text = "hello")))
    }

    @Test
    fun aMenuOptionIsItsPaintedTextElseItsTokenAndNeverTheAnchor() {
        // The human-read label, so an injectivity assertion sees what a user does.
        val item = node(resourceName = null, text = "This device", stateDescription = "this-device", isClickable = true)
        assertEquals("This device", AutomationSemantics.optionValue(item, "picker"))
        // An item painting no text still answers its token.
        assertEquals("this-device", AutomationSemantics.optionValue(item.copy(text = null), "picker"))
        // Not an option: the anchor itself, or a non-clickable label.
        assertNull(AutomationSemantics.optionValue(item.copy(resourceName = "picker"), "picker"))
        assertNull(AutomationSemantics.optionValue(item.copy(isClickable = false), "picker"))
    }

    @Test
    fun aTrainedTopicOptionIsListedByItsName() {
        // `feed-factor-select`'s menu paints a trained topic by its name (the
        // `topic:<hex>` key is the selection's value, never painted) — the
        // option the factor-picker witness reads must be that name.
        val topic = node(resourceName = null, text = "Sourdough", isClickable = true)
        assertEquals("Sourdough", AutomationSemantics.optionValue(topic, "feed-factor-select"))
        // Even were the key carried as a token, the painted name wins.
        val tokened = topic.copy(stateDescription = "topic:0a1b2c")
        assertEquals("Sourdough", AutomationSemantics.optionValue(tokened, "feed-factor-select"))
    }

    // ── the select anchor's text ────────────────────────────────────────

    @Test
    fun aDropdownAnchorAnswersItsTokenNotItsLabel() {
        val anchor = node(
            text = "Word-pattern model",
            stateDescription = "text-model",
            className = AutomationSemantics.SPINNER_CLASS,
        )
        assertEquals("text-model", AutomationSemantics.selectedToken(anchor))
    }

    @Test
    fun aDropdownAnchorWithNoTokenKeepsItsVisibleText() {
        // A label-based picker (the admin tier select) paints no token; its
        // `get_text` stays the label, so nothing already green changes.
        val anchor = node(text = "Basic", className = AutomationSemantics.SPINNER_CLASS)
        assertNull(AutomationSemantics.selectedToken(anchor))
    }

    @Test
    fun aNonDropdownWithAStateTokenKeepsItsVisibleText() {
        // `recipient-resolve-status` carries its `state` on stateDescription
        // but is plain text: `get_text` must read the sentence, `get_attr`
        // the token.
        val status = node(text = "Resolved", stateDescription = "resolved")
        assertNull(AutomationSemantics.selectedToken(status))
        assertEquals("resolved", AutomationSemantics.attrValue(status, "state"))
    }

    // ── the option a select actuates ────────────────────────────────────

    @Test
    fun anOptionMatchesByTokenNeverByLabel() {
        val option = node(resourceName = null, text = "Word-pattern model", stateDescription = "text-model", isClickable = true)
        assertTrue(AutomationSemantics.isOptionFor(option, "text-model", "kind-select"))
        assertFalse(AutomationSemantics.isOptionFor(option, "Word-pattern model", "kind-select"))
    }

    @Test
    fun theAnchorItselfIsNeverTheOption() {
        // Re-selecting the current token: the anchor carries it too, and
        // tapping the anchor again would close the menu it just opened.
        val anchor = node(resourceName = "kind-select", stateDescription = "list", isClickable = true)
        assertFalse(AutomationSemantics.isOptionFor(anchor, "list", "kind-select"))
    }

    @Test
    fun aNonClickableNodeCarryingTheTokenIsNotAnOption() {
        val label = node(resourceName = null, stateDescription = "list", isClickable = false)
        assertFalse(AutomationSemantics.isOptionFor(label, "list", "kind-select"))
    }

    // ── reason (`PlatformDriver.blocked_reason`) ────────────────────────

    /** What `Modifier.paintedReason(reason)` publishes for a blocked control with no state of its own. */
    private fun blockedNode(reason: String, state: String = "") = node(
        isEnabled = false,
        stateDescription = AutomationAttributePack.pack("reason" to reason, "state" to state),
    )

    @Test
    fun aBlockedControlPublishesItsPaintedReasonUnderReason() {
        val reason = "Turn mail on first; then this can be saved."
        assertEquals(reason, AutomationSemantics.attrValue(blockedNode(reason), "reason"))
    }

    @Test
    fun aReasonWithSeparatorCharactersRoundTripsThroughThePack() {
        val reason = "Needs 50% more space; try again later"
        assertEquals(reason, AutomationSemantics.attrValue(blockedNode(reason), "reason"))
    }

    @Test
    fun aReasonPackedBesideAStateKeepsBothReadable() {
        val node = blockedNode("Mail is unavailable", state = "unavailable")
        assertEquals("Mail is unavailable", AutomationSemantics.attrValue(node, "reason"))
        assertEquals("unavailable", AutomationSemantics.attrValue(node, "state"))
    }

    @Test
    fun aLiveControlPublishesNoReason() {
        assertNull(AutomationSemantics.attrValue(node(), "reason"))
    }

    // ── GET /registry ───────────────────────────────────────────────────

    private fun rn(facts: NodeFacts, vararg children: RegistryNode, visible: Boolean = true) =
        RegistryNode(facts, visible, children.toList())

    @Test
    fun registryIndexesEachIdInDocumentOrderAcrossRootsAndScopesByPublishedAncestors() {
        val root1 = rn(
            node(resourceName = null),
            rn(node(resourceName = "list"),
                rn(node(resourceName = "row", text = "a")),
                rn(node(resourceName = null), rn(node(resourceName = "row", text = "b")))),
        )
        val root2 = rn(node(resourceName = "row", text = "c"))
        val recs = AutomationSemantics.registryRecords(listOf(root1, root2))
        assertEquals(listOf("list", "row", "row", "row"), recs.map { it.id })
        assertEquals(listOf(0, 0, 1, 2), recs.map { it.index })
        assertEquals(listOf("", "list[0]", "list[0]", ""), recs.map { it.scope })
        assertEquals(listOf("", "a", "b", "c"), recs.map { it.text })
    }

    @Test
    fun registrySkipsAnInvisibleNodeWithItsSubtree() {
        val hidden = rn(node(resourceName = "sheet"), rn(node(resourceName = "row")), visible = false)
        val recs = AutomationSemantics.registryRecords(listOf(rn(node(resourceName = null), hidden,
            rn(node(resourceName = "row")))))
        assertEquals(listOf("row" to 0), recs.map { it.id to it.index })
    }

    @Test
    fun registryInViewIsTheThreadsInViewportRule() {
        fun at(id: String, frame: String) = rn(node(resourceName = id).copy(frame = frame))
        val recs = AutomationSemantics.registryRecords(listOf(rn(node(resourceName = null),
            at("shown", "0,100,400,50"),
            at("flat", "0,200,400,0"),               // no size: not painted
            at("above", "0,-80,400,50"),             // centre above the screen
            at("under", "0,905,400,50"),             // centre under the compose bar
            at("beside", "500,905,100,50"),          // level with the bar, not under it
            rn(node(resourceName = "dm-text-field").copy(frame = "0,900,400,60"),
                at("dm-send-inner", "10,910,40,40")), // the bar and what it holds
            rn(node(resourceName = "unmeasured")),
        )))
        assertEquals(
            listOf(true, false, false, false, true, true, true, null),
            recs.map { it.inView },
        )
    }

    @Test
    fun registryActuableAndEditableFollowTheNode() {
        val recs = AutomationSemantics.registryRecords(listOf(
            rn(node(resourceName = "b", isClickable = true)),
            rn(node(resourceName = "t", className = AutomationSemantics.EDIT_TEXT_CLASS, isEditable = true)),
            rn(node(resourceName = "l")),
            rn(node(resourceName = "d", isClickable = true, isEnabled = false)),
        ))
        assertEquals(listOf(true, false, false, true), recs.map { it.actuable })
        assertEquals(listOf(false, true, false, false), recs.map { it.editable })
        assertEquals(listOf(true, true, true, false), recs.map { it.enabled })
    }

    @Test
    fun registryAttrsCarryThePaintedStateTheToggleAndTheSelection() {
        assertEquals(mapOf("state" to "pending"),
            AutomationSemantics.registryAttrs(node(stateDescription = "pending")))
        assertEquals(mapOf("copied" to "true", "kind" to "a;b"),
            AutomationSemantics.registryAttrs(node(stateDescription = "copied=true;kind=a%3Bb")))
        assertEquals(mapOf("checked" to "true", "state" to "true"),
            AutomationSemantics.registryAttrs(node(isCheckable = true, isChecked = true)))
        assertEquals(mapOf("state" to "on", "checked" to "false"),
            AutomationSemantics.registryAttrs(node(stateDescription = "on", isCheckable = true)))
        assertEquals(mapOf("selected" to "true"),
            AutomationSemantics.registryAttrs(node().copy(isSelected = true)))
        assertEquals(emptyMap<String, String>(), AutomationSemantics.registryAttrs(node()))
    }
}
