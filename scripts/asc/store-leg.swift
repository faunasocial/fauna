// The App Store leg of a release, after the upload: it takes one uploaded build
// of one version through App Store Connect's processing, gives it the
// version's *What to Test*, attaches it to the internal and the external
// TestFlight groups and submits it to Beta App Review — each step reading App
// Store Connect first and acting only on what is not yet there, so a re-run
// after a red resumes and does nothing twice. The Beta App Review submission
// waits on the acceptance nest: while that nest does not answer from where the
// leg runs (its cloud firewall not yet lifted), the leg submits nothing,
// reports the external track `uploaded` with a note naming the wait, and ends
// green; the job's re-run after the lift submits.
//
// With `--furthest public` the leg goes on to the App Store's public arm, in
// two halves. The first prepares and is never held: the app's iOS App Store
// version of the release's version string (created when absent, released by
// Apple after approval) with the processed TestFlight build; the listing's
// en-US texts on the version and on the app information (*What's New* only
// once the app has a version on sale); the screenshots, a display type's set
// cleared and uploaded whole only when its checksums differ from the tree's;
// the four standing answers — primary category, content rights, the free price
// and the availability without France — set when absent and checked at every
// run, a reading off them red before anything is submitted; and the review
// information without the password and the contact, which no tree holds. The
// second submits to App Review only when the acceptance nest answers, the
// public registry's `:latest` serves the version and the review information
// holds a password and a contact (read for presence alone, never printed and
// never reported); otherwise it reports the `app-store` track `uploaded` with
// a note naming the wait, and ends green.
//
// Owner: docs/goal/architecture/installers/store-review.md § The store legs
// (the App Store row of *How far each leg goes*; *Inside the approved job the
// store steps come last and each one converges*; *The App Store's public
// arm*; *A store's first public release*, the two holds). It runs as a step of the
// public release workflow's `sign` job (Environment `release-macos`), after
// the upload by Apple's own tool, and nowhere else:
//
//     cat scripts/asc/common.swift scripts/asc/store-leg.swift | xcrun swift - \
//         --version <x.y.z> --what-to-test <file> --legs <file> \
//         [--build <n>] [--internal-group <name>] [--external-group <name>] \
//         [--furthest testing|public] [--listing <dir> --images <dir>] \
//         [--processing-wait <s>] [--poll <s>] [--status] [--dry-run] [--fixture <file>]
//
// The key: `FAUNA_ASC_STORE_KEY_FILE` / `_KEY_ID` / `_ISSUER` — the App Manager
// key, from the environment only (common.swift's loader with no local store).
//
// `--what-to-test` is the text as `scripts/store-legs.py text app-store
// what-to-test <version>` printed it (that command refuses a text missing or
// approved for another version); this file sends it verbatim as the build's
// en-US *What to Test* and refuses an empty one.
//
// `--status` reads whether App Store Connect holds the build (exit 0) or not
// (exit 5) and writes nothing: the workflow's upload step asks it first, so a
// re-run never uploads twice.
//
// `--dry-run` checks the inputs and, with a key, reads; it never writes.
//
// `--listing` is the directory `scripts/store-legs.py texts app-store public
// <version> <dir>` wrote, one `<name>.txt` per field (`listingNames`, pinned
// equal to `_store_legs.APP_STORE_LISTING` with `whats-new`), each sent
// verbatim; `--images` holds one directory per App Store Connect display type
// (`APP_IPHONE_…`, `APP_IPAD_…`, an iPhone and an iPad one at least), its PNG
// or JPEG files in file-name order. Both are required with `--furthest public`
// and refused, before any store call, when a file is missing, empty or over
// App Store Connect's length.
//
// `--legs` holds one JSON object per track slot — the furthest TestFlight
// state, and with `--furthest public` the `app-store` track's — each rewritten
// as its state is reached, so a red later in the run leaves the last state the
// store read, in the grammar of `scripts/_store_legs.py` (store, version,
// build, track, state, read, ids, note); `scripts/store-legs.py add` appends
// them to the run artifact `store-legs.json`, which the attempt refuses when it
// reports one store track twice. It never writes `installer/store-review.toml`.
//
// `--fixture` replays recorded replies instead of asking App Store Connect: a
// JSON object mapping `"<METHOD> <path>"` (or a bare path, meaning GET), the
// query string dropped, to a reply body, to `{"_status": <code>, "_body":
// "<text>"}` for a refusal, or to a list of those served in turn (the last
// repeated). Every write is also printed on stderr as `fixture-write: <METHOD>
// <path> <body>`. The acceptance nest's reading is the entry `"PROBE <url>"`
// (a reply is an answer, a `_status` refusal — 0 for no answer — is not, and
// no entry is never an open nest); the public registry's reading of `:latest`
// is `"PROBE latest ghcr.io/faunasocial/nest"` (`{"version": "<x.y.z>"}`, a
// `_status` refusal, or no entry, which never serves the version); an upload
// to Apple's asset store prints `fixture-write: UPLOAD <url> <bytes>`. No key
// is read in that mode; it is how the steps are tested
// (`tests/e2e-unified/tests/test_asc_store_leg.py`).
//
// One `ios-store-leg: <step> OK|FAILED — …` line per step on stderr. Exit
// codes: 0 done; 2, 3, 4 and 64 as common.swift says; 5 App Store Connect
// holds no such build; 6 processing failed, or still processing at the bound
// (the re-run resumes), or a review rejected the build; 7 an input refused (a
// text, an image, `--furthest`); 8 a standing answer App Store Connect reads
// off the leg's (France available, a price other than free, another category
// or content-rights answer) — nothing was submitted.

import Foundation

func say(_ line: String) { FileHandle.standardError.write(("ios-store-leg: " + line + "\n").data(using: .utf8)!) }
func red(_ code: Int32, _ step: String, _ why: String) -> Never { fail(code, "ios-store-leg: \(step) FAILED — \(why)") }

var version: String? = nil
var buildNumber = "1"
var internalGroup = "Fauna internal"
var externalGroup = "Fauna testers"
var furthestSetting = "testing"
var textPath: String? = nil
var legsPath: String? = nil
var processingWait = 1800.0
var poll = 30.0
var statusOnly = false
var dryRun = false
var fixturePath: String? = nil
var listingDir: String? = nil
var imagesDir: String? = nil
let usage = "usage: store-leg.swift --version <x.y.z> --what-to-test <file> --legs <file> [--build <n>] [--internal-group <name>] [--external-group <name>] [--furthest testing|public] [--listing <dir> --images <dir>] [--processing-wait <s>] [--poll <s>] [--status] [--dry-run] [--fixture <file>]"
var args = CommandLine.arguments.dropFirst()
func value(_ flag: String) -> String {
    guard let v = args.popFirst(), !v.isEmpty else { fail(64, "\(flag) needs a value\n\(usage)") }
    return v
}
while let arg = args.popFirst() {
    switch arg {
    case "--version": version = value(arg)
    case "--build": buildNumber = value(arg)
    case "--internal-group": internalGroup = value(arg)
    case "--external-group": externalGroup = value(arg)
    case "--furthest": furthestSetting = value(arg)
    case "--what-to-test": textPath = value(arg)
    case "--legs": legsPath = value(arg)
    case "--processing-wait":
        guard let n = Double(value(arg)), n >= 0 else { fail(64, "--processing-wait needs seconds") }
        processingWait = n
    case "--poll":
        guard let n = Double(value(arg)), n >= 0 else { fail(64, "--poll needs seconds") }
        poll = n
    case "--status": statusOnly = true
    case "--dry-run": dryRun = true
    case "--fixture": fixturePath = value(arg)
    case "--listing": listingDir = value(arg)
    case "--images": imagesDir = value(arg)
    default: fail(64, usage)
    }
}
guard let version = version, version.range(of: #"^\d+\.\d+\.\d+$"#, options: .regularExpression) != nil else {
    fail(64, "--version needs MAJOR.MINOR.PATCH\n\(usage)")
}

// --- the public arm's inputs ------------------------------------------------
// The texts, one file per field as `scripts/store-legs.py texts` wrote them;
// the names are `_store_legs.APP_STORE_LISTING` with `whats-new` (pinned by
// test_asc_store_leg.py). App Store Connect's limits are checked here, before
// the store is asked anything.
let listingNames = ["whats-new", "listing-name", "listing-subtitle", "listing-promotional-text", "listing-description", "listing-keywords", "listing-support-url", "listing-marketing-url", "listing-privacy-url", "review-notes"]
let listingLimits = ["whats-new": 4000, "listing-name": 30, "listing-subtitle": 30, "listing-promotional-text": 170,
                     "listing-description": 4000, "listing-keywords": 100, "review-notes": 4000]
var listing: [String: String] = [:]
var shotSets: [(display: String, files: [(name: String, data: Data)])] = []
func readPublicInputs() {
    guard let dir = listingDir, let images = imagesDir else {
        red(7, "inputs", "furthest = \"public\" needs --listing <dir> (the texts `scripts/store-legs.py texts app-store public <version> <dir>` wrote) and --images <dir>; nothing was sent")
    }
    for name in listingNames {
        let path = (dir as NSString).appendingPathComponent("\(name).txt")
        guard let raw = try? String(contentsOfFile: path, encoding: .utf8) else { red(7, "inputs", "the listing text \(name) is missing from \(dir)") }
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { red(7, "inputs", "the listing text \(name) is empty") }
        if let limit = listingLimits[name], text.count > limit {
            red(7, "inputs", "the listing text \(name) is \(text.count) characters, over App Store Connect's \(limit)")
        }
        if name.hasSuffix("-url"), !(text.hasPrefix("https://") && !text.contains(where: { $0.isWhitespace })) {
            red(7, "inputs", "the listing text \(name) is not one https address")
        }
        listing[name] = text
    }
    let fm = FileManager.default
    guard let displays = try? fm.contentsOfDirectory(atPath: images) else { red(7, "inputs", "the screenshot directory \(images) is not readable") }
    for display in displays.sorted() where !display.hasPrefix(".") {
        guard display.range(of: #"^APP_(IPHONE|IPAD)_[A-Z0-9_]+$"#, options: .regularExpression) != nil else {
            red(7, "inputs", "the screenshot directory \(display) is not an App Store Connect display type (APP_IPHONE_… or APP_IPAD_…)")
        }
        let folder = (images as NSString).appendingPathComponent(display)
        let names = ((try? fm.contentsOfDirectory(atPath: folder)) ?? []).filter {
            let ext = ($0 as NSString).pathExtension.lowercased()
            return ext == "png" || ext == "jpg" || ext == "jpeg"
        }.sorted()
        guard !names.isEmpty, names.count <= 10 else { red(7, "inputs", "the screenshot set \(display) holds \(names.count) images; App Store Connect takes 1 to 10") }
        let files = names.map { name -> (name: String, data: Data) in
            guard let data = fm.contents(atPath: (folder as NSString).appendingPathComponent(name)), !data.isEmpty else {
                red(7, "inputs", "the screenshot \(display)/\(name) is empty or unreadable")
            }
            return (name, data)
        }
        shotSets.append((display, files))
    }
    for family in ["IPHONE", "IPAD"] where !shotSets.contains(where: { $0.display.hasPrefix("APP_\(family)_") }) {
        red(7, "inputs", "the screenshots hold no \(family == "IPHONE" ? "iPhone" : "iPad") set; App Review needs both for an app that runs on both")
    }
}

// --- the inputs, checked before App Store Connect is asked anything ---------
var whatToTest = ""
if !statusOnly {
    guard furthestSetting == "testing" || furthestSetting == "public" else {
        red(7, "inputs", "--furthest is testing or public, got '\(furthestSetting)'")
    }
    guard let path = textPath, let legs = legsPath else { fail(64, usage) }
    guard let raw = try? String(contentsOfFile: path, encoding: .utf8) else {
        red(7, "inputs", "the What to Test text \(path) is not readable")
    }
    whatToTest = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !whatToTest.isEmpty else { red(7, "inputs", "the What to Test text \(path) is empty") }
    // App Store Connect caps whatsNew at 4000 characters.
    guard whatToTest.count <= 4000 else { red(7, "inputs", "the What to Test text is \(whatToTest.count) characters, over App Store Connect's 4000") }
    if furthestSetting == "public" { readPublicInputs() }
    FileManager.default.createFile(atPath: legs, contents: Data())
    say("inputs OK — \(version) build \(buildNumber), What to Test \(whatToTest.count) characters, furthest \(furthestSetting)\(dryRun ? ", dry run" : "")"
        + (furthestSetting == "public" ? ", listing \(listing.count) texts, screenshots \(shotSets.map { "\($0.display) \($0.files.count)" }.joined(separator: ", "))" : ""))
}

// --- the one source of replies ----------------------------------------------
typealias Call = (_ method: String, _ path: String, _ body: [String: Any]?) -> Reply
let call: Call
var haveKey = true
if let path = fixturePath {
    guard let data = FileManager.default.contents(atPath: path),
          let recorded = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    else { fail(64, "--fixture: \(path) is not a readable JSON object") }
    var served: [String: Int] = [:]
    call = { method, requestPath, body in
        let bare = String(requestPath.split(separator: "?", maxSplits: 1)[0])
        let key = "\(method) \(bare)"
        if method != "GET" {
            let text = body.flatMap { try? JSONSerialization.data(withJSONObject: $0, options: [.sortedKeys]) }
                .map { String(decoding: $0, as: UTF8.self) } ?? ""
            FileHandle.standardError.write("fixture-write: \(key) \(text)\n".data(using: .utf8)!)
        }
        var entry = recorded[key] ?? (method == "GET" ? recorded[bare] : nil)
        if let list = entry as? [Any] {
            let n = served[key, default: 0]
            served[key] = n + 1
            entry = list.isEmpty ? nil : list[min(n, list.count - 1)]
        }
        guard let reply = entry as? [String: Any] else {
            if method != "GET" { return .ok(["data": ["id": "fixture-created", "type": "fixture"]]) }
            return .refused(404, "the fixture has no reply for \(key)")
        }
        if let status = reply["_status"] as? Int { return .refused(status, (reply["_body"] as? String) ?? "") }
        return .ok(reply)
    }
} else if dryRun && ProcessInfo.processInfo.environment["FAUNA_ASC_STORE_KEY_FILE"].map({ $0.isEmpty }) ?? true {
    haveKey = false
    call = { _, _, _ in fail(2, "unreachable: a dry run without a key asks nothing") }
} else {
    let cred = loadCredential(prefix: "FAUNA_ASC_STORE", localStore: false)
    let bearer = token(cred)
    call = { method, path, body in send(method, path, body, bearer) }
}

/// One request of any verb: a JSON object on 2xx (an empty object on 204), else the status and body.
func send(_ method: String, _ path: String, _ body: [String: Any]?, _ bearer: String) -> Reply {
    if method == "GET" { return request(path, bearer) }
    guard let url = URL(string: apiBase + path) else { fail(2, "bad request path: \(path)") }
    var req = URLRequest(url: url)
    req.httpMethod = method
    req.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")
    req.setValue("application/json", forHTTPHeaderField: "Content-Type")
    req.timeoutInterval = 60
    if let body = body { req.httpBody = try! JSONSerialization.data(withJSONObject: body) } else { req.setValue(nil, forHTTPHeaderField: "Content-Type") }
    var result: (Data?, URLResponse?, Error?) = (nil, nil, nil)
    let done = DispatchSemaphore(value: 0)
    URLSession.shared.dataTask(with: req) { d, r, e in
        result = (d, r, e)
        done.signal()
    }.resume()
    done.wait()
    if let error = result.2 { fail(2, "\(method) \(path): request failed: \(error.localizedDescription)") }
    let status = (result.1 as? HTTPURLResponse)?.statusCode ?? 0
    let data = result.0 ?? Data()
    guard (200..<300).contains(status) else { return .refused(status, String(decoding: data, as: UTF8.self)) }
    if data.isEmpty { return .ok([:]) }
    return .ok(((try? JSONSerialization.jsonObject(with: data)) as? [String: Any]) ?? [:])
}

func must(_ method: String, _ path: String, _ body: [String: Any]? = nil) -> [String: Any] {
    switch call(method, path, body) {
    case .ok(let object): return object
    case .refused(let status, let text):
        // The store's own words, bounded: the answer a human may need to act on.
        fail(2, "ios-store-leg: \(method) \(path) FAILED — HTTP \(status)\n\(String(text.prefix(2000)))")
    }
}
func get(_ path: String) -> [String: Any] { must("GET", path) }
func rows(_ reply: [String: Any]) -> [[String: Any]] { (reply["data"] as? [[String: Any]]) ?? [] }
func attrs(_ row: [String: Any]) -> [String: Any] { (row["attributes"] as? [String: Any]) ?? [:] }

/// A write: performed, or in a dry run only announced.
func write(_ method: String, _ path: String, _ body: [String: Any]?, _ what: String) -> [String: Any] {
    if dryRun {
        say("dry run — would \(what) (\(method) \(path))")
        return [:]
    }
    return must(method, path, body)
}

func minute() -> String {
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    f.timeZone = TimeZone(identifier: "UTC")
    f.dateFormat = "yyyy-MM-dd'T'HH:mm'Z'"
    return f.string(from: Date())
}

var ids: [String: String] = [:]  // the TestFlight tracks' identifiers
var publicIDs: [String: String] = [:]  // the `app-store` track's
var legSlots: [String: String] = [:]
func leg(_ track: String, _ state: String, _ note: String) {
    guard let path = legsPath, !dryRun else { return }
    let slot = track == "app-store" ? "app-store" : "testflight"
    let object: [String: Any] = [
        "store": "app-store", "version": version, "build": buildNumber, "track": track,
        "state": state, "read": minute(), "ids": slot == "app-store" ? publicIDs : ids,
        "note": track == "testflight-external" ? note + " (public link \(externalLinkOn ? "on" : "off"))" : note,
    ]
    // One leg per store track per run: in each slot the furthest state replaces the one before it.
    legSlots[slot] = String(decoding: try! JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]), as: UTF8.self)
    let lines = ["testflight", "app-store"].compactMap { legSlots[$0] }
    FileManager.default.createFile(atPath: path, contents: (lines.joined(separator: "\n") + "\n").data(using: .utf8)!)
}

if !haveKey {
    say("done — dry run with no key: the inputs hold, App Store Connect was not asked")
    exit(0)
}

// --- the build --------------------------------------------------------------
let app = appID(bundleID: defaultBundleID, keyID: fixturePath == nil ? "the store key" : "fixture", fetch: get)
func findBuild() -> [String: Any]? {
    rows(get(
        "/v1/builds?filter%5Bapp%5D=\(query(app))&filter%5BpreReleaseVersion.version%5D=\(query(version))"
            + "&filter%5Bversion%5D=\(query(buildNumber))&fields%5Bbuilds%5D=version,processingState,uploadedDate,expired"
    )).first
}
guard var build = findBuild(), let buildID = build["id"] as? String else {
    if statusOnly { say("status — App Store Connect holds no \(version) build \(buildNumber): upload it"); exit(5) }
    red(5, "build", "App Store Connect holds no \(version) build \(buildNumber); the upload step comes first")
}
ids["build"] = buildID
if statusOnly {
    say("status — App Store Connect holds \(version) build \(buildNumber) (\(attrs(build)["processingState"] as? String ?? "?")): no upload")
    exit(0)
}

// --- processing, bounded ----------------------------------------------------
let deadline = Date().addingTimeInterval(processingWait)
while true {
    let state = attrs(build)["processingState"] as? String ?? "?"
    if state == "VALID" { break }
    if state == "FAILED" || state == "INVALID" {
        red(6, "processing", "App Store Connect reads \(version) build \(buildNumber) as \(state); the version string is spent, a fix ships as the next patch")
    }
    if Date() >= deadline {
        red(6, "processing", "\(version) build \(buildNumber) is still \(state) after \(Int(processingWait)) s; re-run the job and the leg resumes here")
    }
    if poll > 0 { Thread.sleep(forTimeInterval: poll) }
    guard let again = findBuild() else { red(5, "processing", "the build vanished from App Store Connect while processing") }
    build = again
}
say("processing OK — \(version) build \(buildNumber) is VALID")
leg("testflight-internal", "uploaded", "Processed by App Store Connect.")

// --- What to Test -------------------------------------------------------------
let locale = "en-US"
let localizations = rows(get("/v1/builds/\(query(buildID))/betaBuildLocalizations?fields%5BbetaBuildLocalizations%5D=locale,whatsNew"))
if let existing = localizations.first(where: { (attrs($0)["locale"] as? String) == locale }), let lid = existing["id"] as? String {
    if (attrs(existing)["whatsNew"] as? String) == whatToTest {
        say("what-to-test OK — already set")
    } else {
        _ = write("PATCH", "/v1/betaBuildLocalizations/\(query(lid))", [
            "data": ["type": "betaBuildLocalizations", "id": lid, "attributes": ["whatsNew": whatToTest]],
        ], "replace the build's \(locale) What to Test")
        say("what-to-test OK — replaced")
    }
} else {
    _ = write("POST", "/v1/betaBuildLocalizations", [
        "data": [
            "type": "betaBuildLocalizations",
            "attributes": ["locale": locale, "whatsNew": whatToTest],
            "relationships": ["build": ["data": ["type": "builds", "id": buildID]]],
        ],
    ], "set the build's \(locale) What to Test")
    say("what-to-test OK — set")
}

// --- the groups ---------------------------------------------------------------
// `publicLinkEnabled` is read as a boolean only: the link itself is never
// requested, printed or reported (installers/ios.md § The channel, *The tester round*).
let groups = rows(get("/v1/betaGroups?filter%5Bapp%5D=\(query(app))&limit=200&fields%5BbetaGroups%5D=name,isInternalGroup,hasAccessToAllBuilds,publicLinkEnabled"))
var allBuildsGroups: Set<String> = []  // groups with automatic distribution: they hold every build by definition
var createdGroups: Set<String> = []
let externalPublicLinkLimit = 100  // the tester limit of the external group's public link, set at creation only
var externalLinkOn = false  // what the external group's public link reads: on or off, never the link
func group(_ name: String, isInternal: Bool) -> String {
    if let found = groups.first(where: { (attrs($0)["name"] as? String) == name }), let gid = found["id"] as? String {
        guard (attrs(found)["isInternalGroup"] as? Bool ?? false) == isInternal else {
            red(2, "groups", "the group '\(name)' exists but is \(isInternal ? "external" : "internal"); rename one of them in App Store Connect")
        }
        if !isInternal { externalLinkOn = attrs(found)["publicLinkEnabled"] as? Bool ?? false }
        if (attrs(found)["hasAccessToAllBuilds"] as? Bool ?? false) { allBuildsGroups.insert(gid) }
        return gid
    }
    // A group with no testers is harmless: who the testers are stays the owner's
    // choice, made in the console (store-review.md § The store legs, what stays a human's).
    var attributes: [String: Any] = ["name": name, "isInternalGroup": isInternal, "hasAccessToAllBuilds": false]
    if !isInternal {
        attributes["publicLinkEnabled"] = true
        attributes["publicLinkLimitEnabled"] = true
        attributes["publicLinkLimit"] = externalPublicLinkLimit
        externalLinkOn = true
    }
    let created = write("POST", "/v1/betaGroups", [
        "data": [
            "type": "betaGroups",
            "attributes": attributes,
            "relationships": ["app": ["data": ["type": "apps", "id": app]]],
        ],
    ], "create the \(isInternal ? "internal" : "external") group '\(name)'")
    say("groups — created the \(isInternal ? "internal" : "external") group '\(name)' (no testers: the owner adds them)")
    let gid = ((created["data"] as? [String: Any])?["id"] as? String) ?? "dry-run"
    createdGroups.insert(gid)
    return gid
}
func attach(_ gid: String, _ name: String) {
    if allBuildsGroups.contains(gid) {  // the owner-made group with automatic distribution: nothing to write
        say("groups OK — '\(name)' has access to all builds, so it holds this build with no attach")
        return
    }
    if !createdGroups.contains(gid) {  // a group made this run holds nothing yet
        let held = rows(get("/v1/betaGroups/\(query(gid))/relationships/builds?limit=200")).compactMap { $0["id"] as? String }
        if held.contains(buildID) { say("groups OK — '\(name)' already holds the build"); return }
    }
    _ = write("POST", "/v1/betaGroups/\(query(gid))/relationships/builds", [
        "data": [["type": "builds", "id": buildID]],
    ], "attach the build to '\(name)'")
    say("groups OK — attached the build to '\(name)'")
}
let internalID = group(internalGroup, isInternal: true)
attach(internalID, internalGroup)
ids["internalGroup"] = internalID
func betaDetail() -> [String: Any] {
    switch call("GET", "/v1/builds/\(query(buildID))/buildBetaDetail?fields%5BbuildBetaDetails%5D=internalBuildState,externalBuildState", nil) {
    case .ok(let object): return attrs((object["data"] as? [String: Any]) ?? [:])
    case .refused(let status, let text): fail(2, "ios-store-leg: buildBetaDetail FAILED — HTTP \(status)\n\(String(text.prefix(2000)))")
    }
}
let internalState = betaDetail()["internalBuildState"] as? String ?? "?"
if internalState == "IN_BETA_TESTING" {
    leg("testflight-internal", "serving", "App Store Connect reads the build in beta testing for the internal group.")
    say("internal OK — the internal group is served (IN_BETA_TESTING)")
} else {
    say("internal — App Store Connect reads the build \(internalState) for the internal group")
}

let externalID = group(externalGroup, isInternal: false)
attach(externalID, externalGroup)
ids["externalGroup"] = externalID

// --- the acceptance nest ----------------------------------------------------------
// A reviewer signs in to the acceptance nest; while it sits behind its cloud
// firewall (org-nests.md § fauna.build — the acceptance nest, *Exposure*: the
// owner alone lifts it) a submitted review is rejected and the version string
// is spent. So the submission waits until the nest answers from where this leg
// runs — a hosted runner, outside the firewall's allowlist, as a reviewer is.
// The leg only READS: one unauthenticated request, bounded; only whether a 2xx
// came back is used, the reply itself is untrusted data and never read. The
// address is the cloud-project map's zone apex (`scripts/_cloud_project.py`'s
// ORG_ZONE), spelled once here and pinned equal by test_asc_store_leg.py.
let acceptanceNest = "fauna.build"
let acceptanceProbe = "https://\(acceptanceNest)/api/v1/health"
/// The reading, made once a run: the TestFlight review and the public arm hold on the same answer.
var acceptanceReading: (Bool, String)?
func acceptanceNestAnswers() -> (Bool, String) {
    if let reading = acceptanceReading { return reading }
    let reading = readAcceptanceNest()
    acceptanceReading = reading
    return reading
}
func readAcceptanceNest() -> (Bool, String) {
    if let path = fixturePath {
        // The fixture's reading, keyed "PROBE <url>"; no reading is never an open nest.
        let recorded = FileManager.default.contents(atPath: path)
            .flatMap { (try? JSONSerialization.jsonObject(with: $0)) as? [String: Any] } ?? [:]
        guard let reply = recorded["PROBE \(acceptanceProbe)"] as? [String: Any] else { return (false, "no reading") }
        if let status = reply["_status"] as? Int {
            return ((200..<300).contains(status), status == 0 ? "no answer" : "HTTP \(status)")
        }
        return (true, "HTTP 200")
    }
    guard let url = URL(string: acceptanceProbe) else { return (false, "bad address") }
    var req = URLRequest(url: url)
    req.timeoutInterval = 15
    let session = URLSession(configuration: .ephemeral)
    var status = 0
    var why = "no answer"
    let done = DispatchSemaphore(value: 0)
    session.dataTask(with: req) { _, r, e in
        status = (r as? HTTPURLResponse)?.statusCode ?? 0
        if e != nil { why = "no answer within 15 s" } else { why = "HTTP \(status)" }
        done.signal()
    }.resume()
    done.wait()
    return ((200..<300).contains(status), why)
}

// --- Beta App Review ------------------------------------------------------------
let submissions = rows(get("/v1/betaAppReviewSubmissions?filter%5Bbuild%5D=\(query(buildID))&fields%5BbetaAppReviewSubmissions%5D=betaReviewState"))
var reviewState = "waiting on the acceptance nest"
var betaWaiting = false
if let existing = submissions.first {
    ids["betaAppReviewSubmission"] = existing["id"] as? String ?? ""
    reviewState = attrs(existing)["betaReviewState"] as? String ?? "?"
    say("review OK — already submitted (\(reviewState))")
} else if case let (open, why) = acceptanceNestAnswers(), !open {
    // `uploaded`: on the external track, not submitted — not an open review
    // (store-review.md § The states), so the attempt's `stores` step and
    // `just store-review` read it as not submitted; the re-run submits.
    betaWaiting = true
    if dryRun {
        say("dry run — would wait: the acceptance nest does not answer from here (\(why)); nothing would be submitted")
    } else {
        leg("testflight-external", "uploaded", "Attached to the external group; not submitted to Beta App Review: the acceptance nest does not answer from outside its firewall, so a reviewer could not sign in. The job's re-run after the owner lifts the firewall submits.")
        say("review WAITING — the acceptance nest does not answer from here (\(why)): nothing was submitted to Beta App Review; re-run this job after the owner lifts its firewall")
    }
} else {
    let created = write("POST", "/v1/betaAppReviewSubmissions", [
        "data": [
            "type": "betaAppReviewSubmissions",
            "relationships": ["build": ["data": ["type": "builds", "id": buildID]]],
        ],
    ], "submit the build to Beta App Review")
    let row = (created["data"] as? [String: Any]) ?? [:]
    ids["betaAppReviewSubmission"] = row["id"] as? String ?? ""
    reviewState = attrs(row)["betaReviewState"] as? String ?? "WAITING_FOR_REVIEW"
    say("review OK — submitted to Beta App Review (\(reviewState))")
}
var externalState = "not submitted"
if !betaWaiting {
    externalState = betaDetail()["externalBuildState"] as? String ?? "?"
    switch reviewState {
    case "APPROVED" where externalState == "IN_BETA_TESTING":
        leg("testflight-external", "serving", "Beta App Review approved; App Store Connect reads the build in beta testing for the external group.")
    case "APPROVED":
        leg("testflight-external", "approved", "Beta App Review approved; the external group is not served yet (\(externalState)).")
    case "REJECTED":
        leg("testflight-external", "rejected", "Beta App Review rejected the build; the store's reason is in App Store Connect.")
        red(6, "review", "Beta App Review rejected \(version) build \(buildNumber); the version string is spent")
    default:
        leg("testflight-external", "in-review", "Submitted to Beta App Review for the external group.")
    }
}
let testflightSummary = "internal \(internalState), Beta App Review \(reviewState), external \(externalState)"

// --- the App Store's public arm ---------------------------------------------------
// store-review.md § The store legs, *The App Store's public arm*. Every call is
// the App Manager key's; each reads first and writes only what is not there.

// The four standing answers, each a constant naming its owner, pinned equal to
// the approved App Store listing by test_asc_store_leg.py:
let primaryCategory = "SOCIAL_NETWORKING"  // the listing leads with the feed (the approved listing)
let contentRights = "USES_THIRD_PARTY_CONTENT"  // the posts of the people the user follows (the approved listing)
let freePrice = 0.0  // the bylaws forbid charging users (the approved listing)
let withheldTerritories: Set<String> = ["FRA"]  // export-compliance.md, the App Store paragraph: France excluded
let baseTerritory = "USA"  // the price schedule's base territory; free is free in every territory
// The reviewer's account on the acceptance nest (store-review.md § The review-access
// notes; org-nests.md § fauna.build → Accounts): the user name, never the secret.
let reviewerHandle = "apple-reviewer"
// The public image whose `:latest` the public arm waits on — the reading the
// Play and Microsoft Store legs share (`scripts/_store_legs.py`'s
// `latest_version`), ported here step for step and pinned equal by test.
let imageRepo = "ghcr.io/faunasocial/nest"
let versionLabel = "org.opencontainers.image.version"

let reviewStates: Set<String> = ["WAITING_FOR_REVIEW", "IN_REVIEW"]
let approvedStates: Set<String> = ["PENDING_DEVELOPER_RELEASE", "PENDING_APPLE_RELEASE", "PROCESSING_FOR_DISTRIBUTION", "ACCEPTED"]
let liveStates: Set<String> = ["READY_FOR_DISTRIBUTION", "READY_FOR_SALE"]
let rejectedStates: Set<String> = ["REJECTED", "METADATA_REJECTED", "INVALID_BINARY"]

func versionState(_ row: [String: Any]) -> String {
    (attrs(row)["appVersionState"] as? String) ?? (attrs(row)["appStoreState"] as? String) ?? "?"
}
func dataObject(_ reply: [String: Any]) -> [String: Any]? { reply["data"] as? [String: Any] }
func createdID(_ reply: [String: Any]) -> String? { dataObject(reply)?["id"] as? String }
/// A GET whose 404 means "absent"; any other refusal ends the leg as `must` does.
func getOptional(_ path: String) -> [String: Any]? {
    switch call("GET", path, nil) {
    case .ok(let object): return dataObject(object)
    case .refused(404, _): return nil
    case .refused(let status, let text):
        fail(2, "ios-store-leg: GET \(path) FAILED — HTTP \(status)\n\(String(text.prefix(2000)))")
    }
}
func md5(_ data: Data) -> String { Insecure.MD5.hash(data: data).map { String(format: "%02x", $0) }.joined() }
func nonEmpty(_ value: Any?) -> Bool { ((value as? String) ?? "").trimmingCharacters(in: .whitespaces).isEmpty == false }

/// Write `want`'s fields that differ from `have`'s, as one PATCH (or none).
func patchDiff(_ type: String, _ id: String, _ have: [String: Any], _ want: [String: Any], _ what: String) -> Bool {
    var diff: [String: Any] = [:]
    for (key, value) in want {
        let equal: Bool
        if let w = value as? String { equal = (have[key] as? String) == w } else if let w = value as? Bool { equal = (have[key] as? Bool) == w } else { equal = false }
        if !equal { diff[key] = value }
    }
    if diff.isEmpty { return false }
    _ = write("PATCH", "/v1/\(type)/\(query(id))", ["data": ["type": type, "id": id, "attributes": diff]],
              "replace \(what): \(diff.keys.sorted().joined(separator: ", "))")
    return true
}

/// The version string `:latest` serves, read off the public image's version label
/// (an anonymous pull token; manifests and the config only), or nil and why.
func latestServes() -> (String?, String) {
    if let path = fixturePath {
        let recorded = FileManager.default.contents(atPath: path)
            .flatMap { (try? JSONSerialization.jsonObject(with: $0)) as? [String: Any] } ?? [:]
        guard let reply = recorded["PROBE latest \(imageRepo)"] as? [String: Any] else { return (nil, "no reading") }
        if let status = reply["_status"] as? Int { return (nil, status == 0 ? "no answer" : "HTTP \(status)") }
        return (reply["version"] as? String, "read")
    }
    let parts = imageRepo.split(separator: "/", maxSplits: 1).map(String.init)
    let (registry, repo) = (parts[0], parts[1])
    func registryGet(_ url: String, _ headers: [String: String]) -> [String: Any]? {
        guard let u = URL(string: url) else { return nil }
        var req = URLRequest(url: u)
        req.timeoutInterval = 30
        for (k, v) in headers { req.setValue(v, forHTTPHeaderField: k) }
        var result: (Data?, Int) = (nil, 0)
        let done = DispatchSemaphore(value: 0)
        URLSession(configuration: .ephemeral).dataTask(with: req) { d, r, _ in
            result = (d, (r as? HTTPURLResponse)?.statusCode ?? 0)
            done.signal()
        }.resume()
        done.wait()
        guard (200..<300).contains(result.1), let data = result.0 else { return nil }
        return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    }
    guard let tokenReply = registryGet("https://\(registry)/token?scope=repository:\(repo):pull&service=\(registry)", [:]),
          let bearer = (tokenReply["token"] as? String) ?? (tokenReply["access_token"] as? String), !bearer.isEmpty
    else { return (nil, "the public registry issued no anonymous pull token") }
    let accept = ["application/vnd.oci.image.index.v1+json", "application/vnd.oci.image.manifest.v1+json",
                  "application/vnd.docker.distribution.manifest.list.v2+json",
                  "application/vnd.docker.distribution.manifest.v2+json"].joined(separator: ", ")
    let headers = ["Authorization": "Bearer \(bearer)", "Accept": accept]
    let base = "https://\(registry)/v2/\(repo)"
    guard var manifest = registryGet("\(base)/manifests/latest", headers) else { return (nil, "the public registry did not answer for :latest") }
    if manifest["config"] == nil, let children = manifest["manifests"] as? [[String: Any]] {
        let images = children.filter { (($0["platform"] as? [String: Any])?["architecture"] as? String).map { $0 != "unknown" } ?? false }
        guard let digest = images.first?["digest"] as? String, let child = registryGet("\(base)/manifests/\(digest)", headers) else {
            return (nil, ":latest lists no image manifest")
        }
        manifest = child
    }
    guard let digest = (manifest["config"] as? [String: Any])?["digest"] as? String,
          let config = registryGet("\(base)/blobs/\(digest)", headers),
          let label = ((config["config"] as? [String: Any])?["Labels"] as? [String: Any])?[versionLabel] as? String, !label.isEmpty
    else { return (nil, ":latest carries no version label") }
    return (label, "read")
}

/// One part of Apple's asset upload: the bytes the operation names, to the address it names.
func uploadPart(_ op: [String: Any], _ data: Data, _ display: String) {
    let address = op["url"] as? String ?? ""
    let offset = op["offset"] as? Int ?? 0
    let length = op["length"] as? Int ?? data.count
    let lo = min(max(0, offset), data.count)
    let part = data.subdata(in: lo..<min(data.count, lo + max(0, length)))
    if fixturePath != nil {
        FileHandle.standardError.write("fixture-write: UPLOAD \(address) \(part.count)\n".data(using: .utf8)!)
        return
    }
    guard let url = URL(string: address), url.scheme == "https" else { red(2, "screenshots", "Apple's upload operation for \(display) names no https address") }
    var req = URLRequest(url: url)
    req.httpMethod = op["method"] as? String ?? "PUT"
    req.timeoutInterval = 120
    for header in (op["requestHeaders"] as? [[String: Any]]) ?? [] {
        if let name = header["name"] as? String, let value = header["value"] as? String { req.setValue(value, forHTTPHeaderField: name) }
    }
    req.httpBody = part
    var status = 0
    let done = DispatchSemaphore(value: 0)
    URLSession.shared.dataTask(with: req) { _, r, _ in
        status = (r as? HTTPURLResponse)?.statusCode ?? 0
        done.signal()
    }.resume()
    done.wait()
    guard (200..<300).contains(status) else { red(2, "screenshots", "Apple's asset store answered HTTP \(status) to a \(display) upload; re-run the job") }
}

/// The version's en-US texts; → the localization's id (nil in a dry run that creates it).
func versionTexts(_ versionID: String, onSale: Bool) -> String? {
    var want: [String: Any] = [
        "description": listing["listing-description"]!, "keywords": listing["listing-keywords"]!,
        "promotionalText": listing["listing-promotional-text"]!, "supportUrl": listing["listing-support-url"]!,
        "marketingUrl": listing["listing-marketing-url"]!,
    ]
    // A first version has nothing to tell: What's New is sent once a version is on sale.
    if onSale { want["whatsNew"] = listing["whats-new"]! }
    let localizations = rows(get("/v1/appStoreVersions/\(query(versionID))/appStoreVersionLocalizations?limit=200"))
    var localizationID: String?
    if let existing = localizations.first(where: { (attrs($0)["locale"] as? String) == locale }), let lid = existing["id"] as? String {
        localizationID = lid
        let changed = patchDiff("appStoreVersionLocalizations", lid, attrs(existing), want, "the version's \(locale) texts")
        say("texts OK — the version's \(locale) texts \(changed ? "written where they differed" : "already equal the tree's")")
    } else {
        var attributes = want
        attributes["locale"] = locale
        let created = write("POST", "/v1/appStoreVersionLocalizations", ["data": [
            "type": "appStoreVersionLocalizations", "attributes": attributes,
            "relationships": ["appStoreVersion": ["data": ["type": "appStoreVersions", "id": versionID]]],
        ]], "set the version's \(locale) texts")
        localizationID = createdID(created)
        say("texts OK — the version's \(locale) texts set")
    }
    if !onSale { say("texts — What's New withheld: the app has no version on sale yet") }
    return localizationID
}

/// The app information's en-US texts and its primary category; → the app information's id.
func appInformation() -> String {
    let infos = rows(get("/v1/apps/\(query(app))/appInfos?limit=50"))
    let settled: Set<String> = ["READY_FOR_DISTRIBUTION", "READY_FOR_SALE", "REPLACED_WITH_NEW_INFO"]
    func infoState(_ row: [String: Any]) -> String { (attrs(row)["state"] as? String) ?? (attrs(row)["appStoreState"] as? String) ?? "?" }
    guard let info = infos.first(where: { !settled.contains(infoState($0)) }) ?? infos.first, let infoID = info["id"] as? String else {
        red(2, "texts", "App Store Connect holds no app information for the app")
    }
    let want: [String: Any] = ["name": listing["listing-name"]!, "subtitle": listing["listing-subtitle"]!,
                               "privacyPolicyUrl": listing["listing-privacy-url"]!]
    let localizations = rows(get("/v1/appInfos/\(query(infoID))/appInfoLocalizations?limit=200"))
    if let existing = localizations.first(where: { (attrs($0)["locale"] as? String) == locale }), let lid = existing["id"] as? String {
        let changed = patchDiff("appInfoLocalizations", lid, attrs(existing), want, "the app's \(locale) information")
        say("texts OK — the app's \(locale) information \(changed ? "written where it differed" : "already equals the tree's")")
    } else {
        var attributes = want
        attributes["locale"] = locale
        _ = write("POST", "/v1/appInfoLocalizations", ["data": [
            "type": "appInfoLocalizations", "attributes": attributes,
            "relationships": ["appInfo": ["data": ["type": "appInfos", "id": infoID]]],
        ]], "set the app's \(locale) information")
        say("texts OK — the app's \(locale) information set")
    }
    return infoID
}

/// Each display type's set: untouched when its checksums equal the tree's in order,
/// else cleared and uploaded whole (reserve, upload, commit, delivered).
func screenshots(_ localizationID: String) {
    let sets = rows(get("/v1/appStoreVersionLocalizations/\(query(localizationID))/appScreenshotSets?limit=50"))
    for (display, files) in shotSets {
        var setID: String
        var existing: [[String: Any]] = []
        if let found = sets.first(where: { (attrs($0)["screenshotDisplayType"] as? String) == display }), let sid = found["id"] as? String {
            setID = sid
            existing = rows(get("/v1/appScreenshotSets/\(query(sid))/appScreenshots?limit=50"))
            let have = existing.map { attrs($0)["sourceFileChecksum"] as? String ?? "" }
            let delivered = existing.allSatisfy { ((attrs($0)["assetDeliveryState"] as? [String: Any])?["state"] as? String) != "FAILED" }
            if have == files.map({ md5($0.data) }) && delivered {
                say("screenshots OK — \(display) already equals the tree's (\(files.count))")
                continue
            }
        } else {
            let created = write("POST", "/v1/appScreenshotSets", ["data": [
                "type": "appScreenshotSets", "attributes": ["screenshotDisplayType": display],
                "relationships": ["appStoreVersionLocalization": ["data": ["type": "appStoreVersionLocalizations", "id": localizationID]]],
            ]], "create the \(display) screenshot set")
            setID = createdID(created) ?? "dry-run"
        }
        for old in existing {
            if let oid = old["id"] as? String { _ = write("DELETE", "/v1/appScreenshots/\(query(oid))", nil, "delete a \(display) screenshot the tree no longer holds") }
        }
        for file in files {
            let reserved = write("POST", "/v1/appScreenshots", ["data": [
                "type": "appScreenshots", "attributes": ["fileName": file.name, "fileSize": file.data.count],
                "relationships": ["appScreenshotSet": ["data": ["type": "appScreenshotSets", "id": setID]]],
            ]], "reserve the \(display) screenshot \(file.name)")
            if dryRun { continue }
            guard let shot = dataObject(reserved), let shotID = shot["id"] as? String,
                  let ops = attrs(shot)["uploadOperations"] as? [[String: Any]], !ops.isEmpty
            else { red(2, "screenshots", "App Store Connect gave the \(display) screenshot \(file.name) no upload operations") }
            for op in ops { uploadPart(op, file.data, display) }
            _ = write("PATCH", "/v1/appScreenshots/\(query(shotID))", ["data": [
                "type": "appScreenshots", "id": shotID, "attributes": ["uploaded": true, "sourceFileChecksum": md5(file.data)],
            ]], "commit the \(display) screenshot \(file.name)")
            let deadline = Date().addingTimeInterval(processingWait)
            while true {
                let state = ((attrs(dataObject(get("/v1/appScreenshots/\(query(shotID))?fields%5BappScreenshots%5D=assetDeliveryState")) ?? [:])["assetDeliveryState"]
                    as? [String: Any])?["state"] as? String) ?? "?"
                if state == "COMPLETE" { break }
                if state == "FAILED" { red(6, "screenshots", "App Store Connect failed the \(display) screenshot \(file.name); re-run the job and the set is uploaded again") }
                if Date() >= deadline { red(6, "screenshots", "the \(display) screenshot \(file.name) is still \(state) after \(Int(processingWait)) s; re-run the job and the leg resumes here") }
                if poll > 0 { Thread.sleep(forTimeInterval: poll) }
            }
        }
        say("screenshots OK — \(display): \(files.count) uploaded")
    }
}

/// The four standing answers: set when absent, and a reading off them is red (exit 8)
/// before anything is submitted — the leg holds them true, it does not set them once.
func standingAnswers(_ infoID: String) {
    // (a) The primary category.
    if let current = getOptional("/v1/appInfos/\(query(infoID))/primaryCategory")?["id"] as? String {
        guard current == primaryCategory else {
            red(8, "standing", "App Store Connect reads the primary category \(current), not \(primaryCategory) (store-listing-fauna.md); nothing was submitted")
        }
    } else {
        _ = write("PATCH", "/v1/appInfos/\(query(infoID))", ["data": [
            "type": "appInfos", "id": infoID,
            "relationships": ["primaryCategory": ["data": ["type": "appCategories", "id": primaryCategory]]],
        ]], "set the primary category \(primaryCategory)")
    }
    // (b) The content-rights answer.
    let appRow = dataObject(get("/v1/apps/\(query(app))?fields%5Bapps%5D=contentRightsDeclaration")) ?? [:]
    if let current = attrs(appRow)["contentRightsDeclaration"] as? String {
        guard current == contentRights else {
            red(8, "standing", "App Store Connect reads the content-rights answer \(current), not \(contentRights) (store-listing-fauna.md); nothing was submitted")
        }
    } else {
        _ = write("PATCH", "/v1/apps/\(query(app))", ["data": [
            "type": "apps", "id": app, "attributes": ["contentRightsDeclaration": contentRights],
        ]], "set the content-rights answer \(contentRights)")
    }
    // (c) The price: free.
    var priced = false
    if let schedule = getOptional("/v1/apps/\(query(app))/appPriceSchedule"), let sid = schedule["id"] as? String {
        let manual = get("/v1/appPriceSchedules/\(query(sid))/manualPrices?include=appPricePoint&fields%5BappPricePoints%5D=customerPrice&limit=200")
        let points = ((manual["included"] as? [[String: Any]]) ?? []).filter { ($0["type"] as? String) == "appPricePoints" }
        for point in points {
            let price = attrs(point)["customerPrice"] as? String ?? "?"
            guard Double(price) == freePrice else {
                red(8, "standing", "App Store Connect reads a price of \(price), not free (store-listing-fauna.md); nothing was submitted")
            }
        }
        priced = !points.isEmpty
    }
    if !priced {
        let points = rows(get("/v1/apps/\(query(app))/appPricePoints?filter%5Bterritory%5D=\(baseTerritory)&fields%5BappPricePoints%5D=customerPrice&limit=200"))
        guard let zero = points.first(where: { Double(attrs($0)["customerPrice"] as? String ?? "") == freePrice }), let pid = zero["id"] as? String else {
            red(8, "standing", "App Store Connect offers the app no free price point in \(baseTerritory); nothing was submitted")
        }
        _ = write("POST", "/v1/appPriceSchedules", [
            "data": [
                "type": "appPriceSchedules", "attributes": [String: Any](),
                "relationships": [
                    "app": ["data": ["type": "apps", "id": app]],
                    "baseTerritory": ["data": ["type": "territories", "id": baseTerritory]],
                    "manualPrices": ["data": [["type": "appPrices", "id": "${price}"]]],
                ],
            ],
            "included": [[
                "type": "appPrices", "id": "${price}", "attributes": ["startDate": NSNull()],
                "relationships": ["appPricePoint": ["data": ["type": "appPricePoints", "id": pid]]],
            ]],
        ], "set the price: free")
    }
    // (d) The availability: every territory but those the export posture withholds.
    if let availability = getOptional("/v1/apps/\(query(app))/appAvailabilityV2"), let aid = availability["id"] as? String {
        let territories = rows(get("/v2/appAvailabilities/\(query(aid))/territoryAvailabilities?include=territory&fields%5BterritoryAvailabilities%5D=available,territory&limit=200"))
        for row in territories {
            let territory = ((row["relationships"] as? [String: Any])?["territory"] as? [String: Any]).flatMap { $0["data"] as? [String: Any] }?["id"] as? String ?? "?"
            if withheldTerritories.contains(territory), (attrs(row)["available"] as? Bool) ?? false {
                red(8, "standing", "App Store Connect reads the app available in France (\(territory)); the export posture withholds it (export-compliance.md); nothing was submitted")
            }
        }
    } else {
        let all = rows(get("/v1/territories?limit=200")).compactMap { $0["id"] as? String }
        guard !all.isEmpty else { red(2, "standing", "App Store Connect lists no territories") }
        let entries = all.map { t -> [String: Any] in [
            "type": "territoryAvailabilities", "id": "${\(t)}", "attributes": ["available": !withheldTerritories.contains(t)],
            "relationships": ["territory": ["data": ["type": "territories", "id": t]]],
        ] }
        _ = write("POST", "/v2/appAvailabilities", [
            "data": [
                "type": "appAvailabilities", "attributes": ["availableInNewTerritories": false],
                "relationships": [
                    "app": ["data": ["type": "apps", "id": app]],
                    "territoryAvailabilities": ["data": all.map { ["type": "territoryAvailabilities", "id": "${\($0)}"] }],
                ],
            ],
            "included": entries,
        ], "set the availability: \(all.count - all.filter { withheldTerritories.contains($0) }.count) territories, France withheld")
    }
    say("standing OK — category \(primaryCategory), content rights \(contentRights), free, France withheld")
}

/// The review information's part a tree holds — sign-in required, the reviewer's handle,
/// the notes — and whether App Store Connect holds a password and a contact beside it
/// (read for presence alone: never printed, never reported).
func reviewInformation(_ versionID: String) -> Bool {
    let want: [String: Any] = ["demoAccountRequired": true, "demoAccountName": reviewerHandle, "notes": listing["review-notes"]!]
    guard let detail = getOptional("/v1/appStoreVersions/\(query(versionID))/appStoreReviewDetail"), let did = detail["id"] as? String else {
        let created = write("POST", "/v1/appStoreReviewDetails", ["data": [
            "type": "appStoreReviewDetails", "attributes": want,
            "relationships": ["appStoreVersion": ["data": ["type": "appStoreVersions", "id": versionID]]],
        ]], "set the review information (sign-in, the reviewer's handle, the notes)")
        say("review-information OK — set without the password and the contact")
        _ = created
        return false
    }
    let have = attrs(detail)
    let changed = patchDiff("appStoreReviewDetails", did, have, want, "the review information")
    say("review-information OK — \(changed ? "written where it differed" : "already equals the tree's") (the password and the contact are never written)")
    let secret = nonEmpty(have["demoAccountPassword"])
    let contact = ["contactFirstName", "contactLastName", "contactPhone", "contactEmail"].allSatisfy { nonEmpty(have[$0]) }
    return secret && contact
}

/// The public arm, both halves; → its summary for the done line.
func publicArm() -> String {
    publicIDs["build"] = buildID
    // (1) The version, and whether the app already has one on sale.
    let versions = rows(get("/v1/apps/\(query(app))/appStoreVersions?filter%5Bplatform%5D=IOS&fields%5BappStoreVersions%5D=versionString,platform,appVersionState,appStoreState&limit=200"))
    let onSale = versions.contains { (attrs($0)["versionString"] as? String) != version && liveStates.contains(versionState($0)) }
    var versionID: String?
    var state = "PREPARE_FOR_SUBMISSION"
    var created = false
    if let found = versions.first(where: { (attrs($0)["versionString"] as? String) == version && ((attrs($0)["platform"] as? String) ?? "IOS") == "IOS" }) {
        versionID = found["id"] as? String
        state = versionState(found)
        say("version OK — \(version) exists (\(state))")
    } else {
        let reply = write("POST", "/v1/appStoreVersions", ["data": [
            "type": "appStoreVersions",
            "attributes": ["platform": "IOS", "versionString": version, "releaseType": "AFTER_APPROVAL"],
            "relationships": [
                "app": ["data": ["type": "apps", "id": app]],
                "build": ["data": ["type": "builds", "id": buildID]],
            ],
        ]], "create the App Store version \(version) with build \(buildNumber), released after approval")
        versionID = createdID(reply)
        created = true
        say("version OK — created \(version) with build \(buildNumber), released by Apple after approval")
    }
    if let vid = versionID { publicIDs["appStoreVersion"] = vid }

    // A version past its preparation is read, never written.
    if reviewStates.contains(state) || approvedStates.contains(state) || liveStates.contains(state) || rejectedStates.contains(state) {
        standingAnswers(appInformationID())
        if reviewStates.contains(state) {
            leg("app-store", "in-review", "App Store Connect reads the version \(state); App Review has it, released by Apple on approval.")
        } else if approvedStates.contains(state) {
            leg("app-store", "approved", "App Review approved the version; App Store Connect reads it \(state).")
        } else if liveStates.contains(state) {
            leg("app-store", "serving", "App Store Connect reads the version \(state): Apple released it on approval.")
        } else {
            leg("app-store", "rejected", "App Review rejected the version (\(state)); the store's reason is in App Store Connect.")
            red(6, "app-review", "App Store Connect reads version \(version) \(state); the store's reason is the ask")
        }
        return "App Store version \(state)"
    }

    // (1, cont.) The build.
    if let vid = versionID, !created {
        let attached = getOptional("/v1/appStoreVersions/\(query(vid))/build")?["id"] as? String
        if attached == buildID {
            say("version OK — build \(buildNumber) already attached")
        } else {
            _ = write("PATCH", "/v1/appStoreVersions/\(query(vid))/relationships/build", ["data": ["type": "builds", "id": buildID]],
                      "attach build \(buildNumber) to the version")
            say("version OK — build \(buildNumber) attached")
        }
    }
    // (2, 3) The texts and the screenshots; (5) the review information.
    var holdsSecret = false
    if let vid = versionID {
        if let lid = versionTexts(vid, onSale: onSale) { screenshots(lid) } else { say("dry run — the screenshots are read once the localization exists") }
        let infoID = appInformationID()
        // (4) The standing answers, checked at every run before the second half.
        standingAnswers(infoID)
        holdsSecret = reviewInformation(vid)
    } else {
        say("dry run — the version's texts, screenshots and review information are read once the version exists")
        standingAnswers(appInformationID())
    }

    // --- the second half: the holds, then the submission ---------------------------
    let open = rows(get("/v1/reviewSubmissions?filter%5Bapp%5D=\(query(app))&filter%5Bplatform%5D=IOS&fields%5BreviewSubmissions%5D=state,platform&limit=50"))
        .filter { ["READY_FOR_REVIEW", "WAITING_FOR_REVIEW", "IN_REVIEW", "UNRESOLVED_ISSUES"].contains(attrs($0)["state"] as? String ?? "") }
    if let unresolved = open.first(where: { (attrs($0)["state"] as? String) == "UNRESOLVED_ISSUES" }) {
        publicIDs["reviewSubmission"] = unresolved["id"] as? String ?? ""
        leg("app-store", "rejected", "App Review left the submission with unresolved issues; the store's reason is in App Store Connect.")
        red(6, "app-review", "App Review left version \(version)'s submission with unresolved issues; the store's reason is the ask")
    }
    if let inReview = open.first(where: { reviewStates.contains(attrs($0)["state"] as? String ?? "") }) {
        red(2, "app-review", "another App Review submission is open (\(attrs(inReview)["state"] as? String ?? "?")); version \(version) is added once it is answered — re-run the job then")
    }
    func hold(_ note: String, _ why: String) -> String {
        if dryRun {
            say("dry run — would wait: \(why); nothing would be submitted to App Review")
        } else {
            leg("app-store", "uploaded", note)
            say("app-review WAITING — \(why): nothing was submitted to App Review")
        }
        return "App Review waiting (\(why))"
    }
    let (nestOpen, nestWhy) = acceptanceNestAnswers()
    if !nestOpen {
        return hold("Prepared; not submitted to App Review: the acceptance nest does not answer from outside its firewall, so a reviewer could not sign in. The job's re-run after the owner lifts the firewall submits.",
                    "the acceptance nest does not answer from here (\(nestWhy))")
    }
    let (serving, latestWhy) = latestServes()
    if serving != version {
        return hold("Prepared; not submitted to App Review: the public image's latest tag does not serve \(version) (\(serving.map { "it serves \(String($0.prefix(20)))" } ?? latestWhy)). The stores-only dispatch after the promote submits.",
                    ":latest does not serve \(version)")
    }
    if !holdsSecret && !dryRun {
        return hold("Prepared; not submitted to App Review: the review information holds no reviewer's secret or no review contact. The owner enters the reviewer's secret and the review contact once, on version \(version) in App Store Connect; the stores-only dispatch after that submits.",
                    "the review information holds no reviewer's secret or no contact")
    }
    let submissionID: String
    if let ready = open.first, let rid = ready["id"] as? String {
        submissionID = rid
        say("app-review OK — reusing the open submission")
    } else {
        let reply = write("POST", "/v1/reviewSubmissions", ["data": [
            "type": "reviewSubmissions", "attributes": ["platform": "IOS"],
            "relationships": ["app": ["data": ["type": "apps", "id": app]]],
        ]], "open an App Review submission")
        submissionID = createdID(reply) ?? "dry-run"
    }
    publicIDs["reviewSubmission"] = submissionID
    let vid = versionID ?? "dry-run"
    let items = open.isEmpty ? [] : rows(get("/v1/reviewSubmissions/\(query(submissionID))/items?include=appStoreVersion&limit=50"))
    let holdsVersion = items.contains {
        (((($0["relationships"] as? [String: Any])?["appStoreVersion"] as? [String: Any])?["data"] as? [String: Any])?["id"] as? String) == vid
    }
    if !holdsVersion {
        _ = write("POST", "/v1/reviewSubmissionItems", ["data": [
            "type": "reviewSubmissionItems",
            "relationships": [
                "reviewSubmission": ["data": ["type": "reviewSubmissions", "id": submissionID]],
                "appStoreVersion": ["data": ["type": "appStoreVersions", "id": vid]],
            ],
        ]], "add version \(version) to the submission")
    }
    let submitted = write("PATCH", "/v1/reviewSubmissions/\(query(submissionID))", ["data": [
        "type": "reviewSubmissions", "id": submissionID, "attributes": ["submitted": true],
    ]], "submit version \(version) to App Review")
    let submittedState = (dataObject(submitted).map { attrs($0)["state"] as? String } ?? nil) ?? "WAITING_FOR_REVIEW"
    leg("app-store", "in-review", "Submitted to App Review with release after approval.")
    say("app-review OK — version \(version) submitted to App Review (\(submittedState))")
    return "App Review \(submittedState)"
}
var appInformationCache: String?
func appInformationID() -> String {
    if let id = appInformationCache { return id }
    let id = appInformation()
    appInformationCache = id
    return id
}

let publicSummary = furthestSetting == "public" ? ", " + publicArm() : ""
say("done — \(version) build \(buildNumber): \(testflightSummary)\(publicSummary)\(dryRun ? " (dry run: nothing written)" : "")")
