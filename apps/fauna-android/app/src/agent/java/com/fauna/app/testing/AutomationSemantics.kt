package com.fauna.app.testing

/**
 * The facts the androidTest bridge (`androidTest/.../bridge/ElementOps.kt`)
 * reads off one accessibility node, lifted off `AccessibilityNodeInfo` so the
 * read rules in [AutomationSemantics] are pure and unit-pinned
 * (`AutomationSemanticsTest`) — the bridge itself only ever runs on a device,
 * and the vocabulary is exactly the part three other apps got wrong on their
 * first pass.
 *
 * Lives in the debug source set beside [TestAgent]: the automation surface is
 * compiled out of release artifacts (e2e convention 15), and the debug variant
 * is what `androidTest` and `testDebugUnitTest` both see.
 */
data class NodeFacts(
    /** `viewIdResourceName` — a Compose `testTag` under `testTagsAsResourceId`. */
    val resourceName: String?,
    val text: String?,
    /** Compose `Modifier.semantics { stateDescription = … }` — this app's one
     *  carrier for a string state attribute (`recipient-resolve-status`'s
     *  `state`, the room class token, a [com.fauna.app.ui.components.TokenSelect]'s
     *  selected token). */
    val stateDescription: String?,
    /** The accessibility class — `android.widget.Spinner` for a `Role.DropdownList`
     *  anchor, `android.widget.CheckBox` for a `Role.Checkbox`, … */
    val className: String?,
    val isCheckable: Boolean,
    val isChecked: Boolean,
    val isEnabled: Boolean,
    val isClickable: Boolean,
    /** `AccessibilityNodeInfo.isEditable` — a text field a user can type into;
     *  a read-only field (an `ExposedDropdownMenuBox` anchor) is not. */
    val isEditable: Boolean = false,
    /** The node's on-screen rect as `"x,y,w,h"` ([AutomationSemantics.frameOf]) —
     *  the `frame` attribute. Accessibility bounds are CLIPPED to the visible
     *  part, as windows' UIA rects are; `null` when not read. */
    val frame: String? = null,
    /** `AccessibilityNodeInfo.isSelected` — Compose `semantics { selected = … }`
     *  (a message's `dm-message-timestamp` marks the selected message). */
    val isSelected: Boolean = false,
)

/**
 * The bridge's read rules over [NodeFacts] — the android twin of linux's
 * `automation/agent.rs::attr` vocabulary, so one cross-app
 * `driver.get_attr(id, name)` / `get_text(select)` / `select(id, token)`
 * reads the same thing on both.
 */
object AutomationSemantics {
    /** The accessibility class Compose reports for a `Role.DropdownList` node. */
    const val SPINNER_CLASS = "android.widget.Spinner"

    /** The accessibility class Compose reports for a text field. */
    const val EDIT_TEXT_CLASS = "android.widget.EditText"

    /**
     * `GET /element/attr?attr=[name]`. The precedence mirrors linux's agent:
     * an EXPLICIT painted value (here `stateDescription`; there a
     * `test-attr-{name}-{value}` marker class) always wins, and only an
     * unmarked toggle falls back to its live checked state spelled
     * `"true"`/`"false"` — never `"on"`/`"off"`, which an element wanting
     * those literals paints itself (`MailExportScreen`'s mailbox boxes do).
     * `null` = the element carries no such attribute, which the driver
     * collapses with "element missing" (`drivers/http_bridge.py::get_attr`).
     */
    fun attrValue(node: NodeFacts, name: String): String? = when (name) {
        "enabled" -> flag(node.isEnabled)
        "disabled" -> flag(!node.isEnabled)
        "text" -> node.text
        // `state` / `checked`: the two names the cross-app tests read a toggle
        // by (tui publishes `checked` for every checkbox; `state` is the older
        // idiom) — same answer, same precedence.
        "state", "checked" -> paintedAttr(node, name)
            ?: if (node.isCheckable) flag(node.isChecked) else null
        // `frame`: the node's own screen geometry, never a painted value —
        // what `actions/events.py`'s day-timeline measurement reads (windows
        // publishes the same `"x,y,w,h"` shape off UIA).
        "frame" -> node.frame
        // `selected`: the node's live selected state spelled `"true"`/`"false"` (a
        // Compose `semantics { selected }`, always set, so a test tells "not
        // selected" from "no such attribute"); an explicitly painted value wins,
        // as for `state`.
        "selected" -> paintedAttr(node, name) ?: flag(node.isSelected)
        // `options`: a picker's option set lives in its OPENED menu, never on
        // the anchor node, so the bridge answers a select's anchor itself
        // ([optionValue] over the menu, [optionsJson]); every other node
        // carries no option set — an explicit `null`, never the painted
        // `stateDescription` (a `TokenSelect` anchor's is its SELECTED token).
        "options" -> null
        // Any other name — `class`, `role`, `copied`, `kind`, … — is the one
        // string attribute a node can publish, on its `stateDescription`; a
        // node publishing several packs them there ([packedValue]).
        else -> paintedAttr(node, name)
    }

    /**
     * The per-key reading of a `stateDescription` that carries SEVERAL
     * attributes — the reader half of
     * [com.fauna.app.ui.util.AutomationAttributePack], the same grammar
     * windows' bridge holds (`tests/e2e-unified/flaui-bridge/PackedAttr.cs`):
     * two or more `key=value` pairs joined by `;`, each key lowercase kebab
     * (`[a-z][a-z0-9-]*`), a value running from its key's first `=` to the
     * next `;`, `%` written `%25` and `;` written `%3B`.
     *
     * Returns `null` when [painted] is NOT a pack — the caller keeps it
     * verbatim, since most nodes publish one bare value (a token, an id that
     * may end in base64 `=`); otherwise a holder whose `value` is [key]'s
     * unescaped value, or `null` when the pack names no such key (the
     * attribute is not set).
     */
    fun packedValue(painted: String?, key: String): Packed? {
        if (painted.isNullOrEmpty()) return null
        val pairs = painted.split(';')
        if (pairs.size < 2) return null
        var found: String? = null
        for (pair in pairs) {
            val eq = pair.indexOf('=')
            if (eq <= 0 || !isKey(pair.substring(0, eq))) return null
            if (found == null && pair.substring(0, eq) == key) found = unescape(pair.substring(eq + 1))
        }
        return Packed(found)
    }

    /** [packedValue]'s answer for a pack: [value] is `null` when the key is absent. */
    data class Packed(val value: String?)

    /**
     * What `GET /element/text` answers for a select's anchor: the selected
     * TOKEN when the node is a dropdown (the widget-type-aware read the raw-
     * value select contract needs — `personalization-trained-factor-publish-
     * kind-select` round-trips `list`/`text-model`, never the label), `null`
     * for everything else so the caller keeps the node's visible text.
     */
    fun selectedToken(node: NodeFacts): String? =
        if (node.className == SPINNER_CLASS) painted(node) else null

    /**
     * Whether [node] anchors a menu the `options` read may open: a
     * [com.fauna.app.ui.components.TokenSelect] anchor ([SPINNER_CLASS]), or
     * the READ-ONLY text field an `ExposedDropdownMenuBox` anchors with
     * `menuAnchor()` — the admin guardian, web-apex and DNS pickers, which
     * paint the option's label in the field and keep no token. An editable
     * text field is never a picker: its `options` stay `null`.
     */
    fun isMenuAnchor(node: NodeFacts): Boolean =
        node.className == SPINNER_CLASS || (node.className == EDIT_TEXT_CLASS && !node.isEditable)

    /**
     * Whether [node] is the menu option `select(anchorId, value)` should
     * actuate: a clickable node carrying [value] as its `stateDescription`
     * that is NOT the anchor itself — the anchor also carries the currently
     * selected token, and re-selecting it must not re-tap the anchor (which
     * would close the menu it just opened).
     */
    fun isOptionFor(node: NodeFacts, value: String, anchorId: String): Boolean =
        node.isClickable && node.resourceName != anchorId && node.stateDescription == value

    /**
     * One node of an opened select menu, as the `options` attr lists it: a
     * clickable item's PAINTED text — the contract is option TEXTS
     * (`drivers/base.py::option_texts`; the admin pickers' injectivity
     * assertion is over what the human reads, which a token would hide) —
     * falling back to its `stateDescription` token only for an item that
     * paints no text; `null` for anything that is not an option (a
     * non-clickable node, the anchor itself).
     */
    fun optionValue(node: NodeFacts, anchorId: String): String? =
        if (!node.isClickable || node.resourceName == anchorId) null
        else node.text?.takeIf { it.isNotEmpty() } ?: painted(node)

    /**
     * The `options` attr's wire value: every option the picker paints, in
     * paint order, JSON-encoded — the contract `drivers/base.py::option_texts`
     * reads and tui, web, apple, linux and windows serve. An empty list
     * encodes as `"[]"`: zero options is a distinct fact from a non-picker's
     * `null`. Hand-encoded so the rule stays JVM-pure (`org.json` is an
     * android.jar stub under a plain unit test).
     */
    fun optionsJson(values: List<String>): String =
        values.joinToString(",", "[", "]") { jsonString(it) }

    private fun jsonString(s: String): String = buildString {
        append('"')
        for (c in s) {
            when {
                c == '"' -> append("\\\"")
                c == '\\' -> append("\\\\")
                c < ' ' -> append("\\u%04x".format(c.code))
                else -> append(c)
            }
        }
        append('"')
    }

    /** `"x,y,w,h"` — the `frame` wire shape every bridge answers. */
    fun frameOf(x: Int, y: Int, w: Int, h: Int): String = "$x,$y,$w,$h"

    /**
     * `GET /registry`: every published node of the frame, as the cross-app
     * record (`tests/e2e-unified/drivers/base.py::registry_snapshot`). The
     * walk is document order over [roots] (the active window's first, the
     * order `UiObject2` lookups see), so a record's `index` is the occurrence
     * index the driver addresses that id with. A node not visible to the user
     * is skipped with its subtree: UiAutomator reports neither, and a record
     * the driver cannot address would be a finding no one can re-drive.
     * `scope` is the published ancestors as `id[index]` joined by `/`, as
     * linux's registry spells it.
     */
    fun registryRecords(roots: List<RegistryNode>): List<RegistryRecord> {
        val counters = HashMap<String, Int>()
        val out = ArrayList<RegistryRecord>()
        val scope = ArrayList<String>()
        fun visit(node: RegistryNode) {
            if (!node.visible) return
            val id = node.facts.resourceName?.takeIf { it.isNotEmpty() }
            if (id != null) {
                val index = counters.getOrDefault(id, 0)
                counters[id] = index + 1
                out.add(record(node.facts, id, index, scope.joinToString("/")))
                scope.add("$id[$index]")
            }
            node.children.forEach(::visit)
            if (id != null) scope.removeAt(scope.size - 1)
        }
        roots.forEach(::visit)
        val bar = out.firstOrNull { it.id == COMPOSE_BAR_ID }?.let { parseFrame(it.frame) }
        return out.map { it.copy(inView = inView(it, bar)) }
    }

    /** The open thread's pinned compose bar — the one element that can cover
     *  another inside the window (`drivers/android.py::in_viewport`). */
    const val COMPOSE_BAR_ID = "dm-text-field"

    /**
     * A record's `in_view` — the frame record's frame
     * (`tests/e2e-unified/drivers/http_bridge.py::visible_ids`), measured in
     * the registry walk so the frame is one read, never one per element. The
     * rule is `drivers/android.py::in_viewport`'s in this app's geometry: the
     * node's frame (screen bounds, already clipped to the window) has a
     * non-zero size, its vertical centre is on screen, and its centre is not
     * under the pinned compose bar — which would otherwise hide a bubble
     * scrolled beneath it — the bar itself and what it holds excepted. `null`
     * when the frame cannot be parsed: unmeasured, never "out of view".
     */
    fun inView(record: RegistryRecord, bar: IntArray?): Boolean? {
        val f = parseFrame(record.frame) ?: return null
        if (f[2] <= 0 || f[3] <= 0) return false
        val cx = f[0] + f[2] / 2.0
        val cy = f[1] + f[3] / 2.0
        if (cy < 0) return false
        val ownBar = record.id == COMPOSE_BAR_ID ||
            record.scope.split('/').any { it.startsWith("$COMPOSE_BAR_ID[") }
        if (bar != null && !ownBar &&
            cx >= bar[0] && cx < bar[0] + bar[2] && cy >= bar[1] && cy < bar[1] + bar[3]
        ) {
            return false
        }
        return true
    }

    /** `"x,y,w,h"` back to its four integers; `null` for anything else. */
    fun parseFrame(frame: String): IntArray? {
        val parts = frame.split(',')
        if (parts.size != 4) return null
        val ints = parts.map { it.trim().toIntOrNull() ?: return null }
        return ints.toIntArray()
    }

    /**
     * A record's `attrs` — the state a frame comparison must see when the
     * text stays put: every key of a packed `stateDescription`, a bare one as
     * `state` (the name [attrValue] answers it under first), a toggle's live
     * `checked` (and `state`, when nothing is painted — [attrValue]'s
     * precedence), and `selected` when the node is selected.
     */
    fun registryAttrs(node: NodeFacts): Map<String, String> {
        val out = LinkedHashMap<String, String>()
        val bare = painted(node)
        if (bare != null) {
            val pairs = bare.split(';')
            if (packedValue(bare, pairs.first().substringBefore('=')) != null) {
                for (pair in pairs) out[pair.substringBefore('=')] = unescape(pair.substringAfter('='))
            } else {
                out["state"] = bare
            }
        }
        if (node.isCheckable) {
            out.putIfAbsent("checked", flag(node.isChecked))
            out.putIfAbsent("state", flag(node.isChecked))
        }
        if (node.isSelected) out.putIfAbsent("selected", "true")
        return out
    }

    private fun record(node: NodeFacts, id: String, index: Int, scope: String) = RegistryRecord(
        id = id,
        index = index,
        enabled = node.isEnabled,
        actuable = node.isClickable || node.isCheckable || node.className == SPINNER_CLASS,
        editable = node.isEditable,
        scope = scope,
        frame = node.frame ?: "",
        text = node.text ?: "",
        attrs = registryAttrs(node),
    )

    private fun painted(node: NodeFacts): String? =
        node.stateDescription?.takeIf { it.isNotEmpty() }

    /** [name]'s painted value: its key's value out of a pack, else the bare paint. */
    private fun paintedAttr(node: NodeFacts, name: String): String? {
        val bare = painted(node)
        val packed = packedValue(bare, name) ?: return bare
        return packed.value?.takeIf { it.isNotEmpty() }
    }

    private fun isKey(key: String): Boolean =
        key.isNotEmpty() && key[0] in 'a'..'z' && key.all { it in 'a'..'z' || it in '0'..'9' || it == '-' }

    // `%3B` before `%25`: the writer escaped `%` first, so a literal "%3B" in a
    // value was written "%253B" — undoing `%25` first would turn it into `;`.
    private fun unescape(value: String): String = value.replace("%3B", ";").replace("%25", "%")

    private fun flag(on: Boolean): String = if (on) "true" else "false"
}

/** One accessibility node as [AutomationSemantics.registryRecords] walks it. */
data class RegistryNode(
    val facts: NodeFacts,
    /** `AccessibilityNodeInfo.isVisibleToUser`. */
    val visible: Boolean,
    val children: List<RegistryNode> = emptyList(),
)

/**
 * One `GET /registry` record — the cross-app shape
 * (`tests/e2e-unified/drivers/base.py::registry_snapshot`). `declares_enabled`
 * is always `false` on the wire: android has no offline-gate declaration seam,
 * so no `enabled` here was declared, only read.
 */
data class RegistryRecord(
    val id: String,
    val index: Int,
    val enabled: Boolean,
    val actuable: Boolean,
    val editable: Boolean,
    val scope: String,
    val frame: String,
    val text: String,
    val attrs: Map<String, String>,
    /** [AutomationSemantics.inView] — set by [AutomationSemantics.registryRecords]. */
    val inView: Boolean? = null,
)
