# Installing the Fauna app

> **The honest version first:** Fauna is in closed alpha. Released versions, the first of them 0.1.6, are published on the project's [releases page](https://github.com/faunasocial/fauna/releases), with downloads of the macOS, Windows, Linux and terminal apps; the Android app is in Google Play's invitation-only testing, and the web app needs no install at all. For the iOS app, and for an app on a system those downloads do not cover, running it today means **building it from source**. Every app below builds and runs; that is what "available" means on this page.

## The no-install option: the web app

A Fauna server (nest) run from Fauna's container image serves the full web app itself at the address below:

```
https://<the-nest's-domain-or-ip>/app/
```

If you have a nest to connect to — yours or a friend's — open that address in
any modern browser and follow [Getting started](getting-started.md). Nothing
to install, and it's the same app as the native apps.

One thing to know before you use it for a nest you don't run yourself: the
app at that address comes from the nest, so you are trusting whoever runs the
nest with the code you run, not only with your data. For your own nest that
is exactly right. For someone else's nest, the safer choice is a native app (below), which you download from the project's releases page or build from its source rather than load from the nest.

## Building the native apps

All apps share one repository and one Rust core. Clone it, and the pinned
Rust toolchain installs itself on the first `cargo` run. Builds are
orchestrated with [`just`](https://github.com/casey/just). Each app below
has a `README.md` with the details; the short version:

### Linux (GTK4)

Native desktop app.

**Installing a release.** Each pre-release and release since 0.1.7 publishes the app as one archive per processor, `fauna-desktop-x86_64-linux.tar.gz` for Intel and AMD processors and `fauna-desktop-aarch64-linux.tar.gz` for ARM ones, each carrying the app together with the sync agent it uses, its menu entry and its icon (0.1.6 published the app's program file alone). It needs GTK 4.12 and libadwaita 1.5 or newer, which Ubuntu 24.04, Debian 13, Fedora 40 and later releases have. Verify the download as the project's [code signing policy](https://fauna.social/code-signing-policy#how-to-check-a-signature) describes (see also *Checking you have the official app* below), unpack it, and run the `install.sh` inside it — it installs the app into `~/.local` (or `/usr/local` when run with `sudo`) and adds it to your applications menu, and `./install.sh --uninstall` removes it again (`sudo ./install.sh --uninstall` if you installed it with `sudo`).

**Building from source** instead, on Debian/Ubuntu:

```sh
sudo apt install build-essential pkg-config libssl-dev cmake clang \
                 libgtk-4-dev libadwaita-1-dev libdbus-1-dev
just linux-run          # build + launch
just linux-install      # install to ~/.local
```

Details: [`apps/fauna-linux/README.md`](../../apps/fauna-linux/README.md).

### macOS (SwiftUI)

**Installing a release.** Each pre-release and release since 0.1.6 publishes the app for Macs with Apple silicon as a disk image named after its version, such as `Fauna-0.1.6.dmg`; there is no download for a Mac with an Intel processor. Verify the download as the project's [code signing policy](https://fauna.social/code-signing-policy#how-to-check-a-signature) describes (see also *Checking you have the official app* below), open it, and drag Fauna into your Applications folder. The app is signed with the project's Apple Developer ID and notarized by Apple, and macOS checks both itself when you first open it.

**Building from source** instead needs a Mac with Xcode command-line tools.

```sh
just mac-debug          # builds the FaunaMacOS product via SwiftPM
```

Details: [`apps/fauna-apple/README.md`](../../apps/fauna-apple/README.md).

### iOS (SwiftUI)

Needs a Mac with Apple silicon and Xcode, and runs in the iOS simulator: the
shared core is built for the simulator on Apple silicon only, not for the
simulator on an Intel Mac. Building for your own iPhone is not covered here: the
project signs device builds only for the App Store, with the project's own
developer team, and the app's bundle identifiers and the app group it shares
with its extensions are registered to that team, so a build under your own team
first needs those identifiers and the signing changed in the project and in the
source. From the repository root, build the shared core in the form a Debug
build needs, then open the Xcode project and build and run its `Fauna-iOS`
scheme on a simulator:

```sh
just apple-ffi-test                     # the shared core a Debug build links
open apps/fauna-apple/Fauna.xcodeproj   # then build and run Fauna-iOS
```

Details: [`apps/fauna-apple/README.md`](../../apps/fauna-apple/README.md).

### Android (Jetpack Compose)

**Installing from Google Play.** If the project invited you to test the Android app, you don't need to build it: open the link in your invitation on your Android phone, signed in to Google with the account the invitation was sent to, accept the invitation, and install Fauna from Google Play through the link on that page. Only the Google accounts the project invited can install it this way.

**Building from source** instead needs JDK 21 + the Android SDK — setup walkthrough in
[`apps/fauna-android/BUILD-SETUP.md`](../../apps/fauna-android/BUILD-SETUP.md).

```sh
just android-debug      # builds the APK (shared core via UniFFI)
```

Details: [`apps/fauna-android/README.md`](../../apps/fauna-android/README.md).

### Windows (WinUI 3)

**Installing a release.** The Windows installer is published once per processor, `Fauna-Setup-x64.msi` for Intel and AMD processors and `Fauna-Setup-arm64.msi` for ARM ones. A release that leaves the Windows app out has neither file, and the [apps page](https://fauna.social/apps) links them from the newest release that has them. Run the installer to install the desktop app and, with it, the terminal app (the "Fauna Terminal App" choice, on by default; see *Terminal (TUI)* below); it can also install a nest on the same computer (see *From the Windows installer* below). The installer carries no Windows code signature, so Windows warns about an unknown publisher when you run it: before you do, verify the download as the project's [code signing policy](https://fauna.social/code-signing-policy#how-to-check-a-signature) describes (see also *Checking you have the official app* below).

**Building from source** instead needs Visual Studio's MSBuild and the .NET SDK; the XAML app must be built
with MSBuild (not `dotnet build`).

Details: [`apps/fauna-windows/README.md`](../../apps/fauna-windows/README.md).

### Terminal (TUI)

A seventh app, `fauna-tui` (a Rust terminal UI built on ratatui +
crossterm), runs on Linux, macOS and Windows alike — full-screen, keyboard
and mouse driven, no display server needed. Handy over SSH or on a headless
box.

**Installing a release.** The terminal app comes as one archive per processor for Linux and for Windows, and since 0.1.6 for macOS too (`fauna-tui-x86_64-linux.tar.gz` and `fauna-tui-aarch64-linux.tar.gz` for Linux, the same names with `darwin` in place of `linux` for macOS, and `fauna-tui-x64-windows.zip` and `fauna-tui-arm64-windows.zip` for Windows, which names the processors differently: `x86_64` and `x64` are for Intel and AMD processors, `aarch64` and `arm64` for ARM ones, Apple silicon included), each carrying the app together with the sync agent it drives and `fauna-cli`, the program an AI assistant runs to work in Fauna. A release that leaves the Windows app out has no Windows archive, and the [apps page](https://fauna.social/apps) links the Windows archives from the newest release that has them. Verify the download as the project's [code signing policy](https://fauna.social/code-signing-policy#how-to-check-a-signature) describes (see also *Checking you have the official app* below), unpack it, and on Linux or macOS run the `install.sh` inside it — it copies the programs into `~/.local/bin` (or `/usr/local/bin` when run with `sudo`), and `./install.sh --uninstall` removes them again (`sudo ./install.sh --uninstall` if you installed them with `sudo`). On Windows, unpack the zip into a folder on your `PATH`. The Windows installer also installs the terminal app, with `fauna-cli`, alongside the desktop app (the "Fauna Terminal App" choice, on by default), so with it you have both already.

**Building from source** instead:

```sh
just tui-debug          # or: cargo build -p fauna-tui
```

The app tells you when a newer release is out: press **Check for Updates**
on the Settings page and, if there is one, it names the version and the
release page to get it from. It also looks once by itself each time you sign
in, and shows the same note on the Settings page if a newer release is out.
That look asks only your own server, which keeps track of new releases, so
signing in contacts no one else.
It never checks again behind your back, and nothing is downloaded or
installed for you.

## Checking you have the official app

Fauna is free software, so anyone may build it and share it. Official app
downloads are published on the project's [releases
page](https://github.com/faunasocial/fauna/releases). To check a download,
compare its SHA-256 hash with the one the releases page lists; the page at
`https://fauna.social/apps` gives the command for Windows, macOS and Linux.

Today, during the closed alpha, the only official app on any store is the Android app in Google Play's invitation-only testing, which you can reach only from an invitation the project sent you, and the only official app downloads are the releases and pre-releases on the project's [releases page](https://github.com/faunasocial/fauna/releases), and the project's [code signing policy](https://fauna.social/code-signing-policy#how-to-check-a-signature) says how to check that a file from them is ours. So right now the rule is short: **any other store entry, and any app download from anywhere else, presenting itself as Fauna Social's app is not ours.** If you find one, write to `hello@fauna.social` with where you saw it. The server is published too, as the
project's container image `ghcr.io/faunasocial/nest`: the **Dev** update channel's development builds are published, a numbered release is published on the **Test** channel, and released versions are published on the **Stable** channel.

## The server

The nest server is its own guide: [on the internet](nest-internet-setup.md) or [at home](nest-home-setup.md). Both run the nest from the project's container image, the recommended way to run a nest on a server. For development, `just docker-run` builds and runs a local nest container with the web app at `https://localhost:3443/app/`.

### From the Windows installer

The Windows installer can also set up a nest on the computer it installs on: tick its "Nest Service" choice, which is off by default. The nest then runs as a service that starts with the computer and keeps running with nobody signed in, and your other devices reach it at the computer's address on your network. On its first start it writes a one-time claim code to the file `C:\ProgramData\Fauna\nest\claim-code` on that computer. To claim the nest, set up the Fauna app on one of your devices with a handle at that address — `you@192.168.1.50`, with the computer's real address after the `@`, as [Claim it from the app](nest-home-setup.md#step-7--claim-it-from-the-app) explains — and enter the claim code when asked. If another device cannot reach the nest, check that it is on the same network as that computer and that you typed the computer's current address. The installer adds a Windows Firewall rule named "Fauna Nest (HTTPS)" that lets other devices connect to the nest on port 443: check that the rule is still there and turned on, that no other firewall program on that computer blocks the connection, and that no other program on that computer already uses port 443.

## What "alpha" means for you

- Expect rough edges, and expect to update often (the apps and server evolve together; during the 0.1 versions an update may need a fresh install of the app or the nest, and from 0.2.0 on, apps and servers within a major version stay compatible in both directions).
- During the 0.1 versions an update may need a fresh start, so export anything you want to keep first; from 0.2.0 on, updates never require wiping the nest. Your data stays exportable from your own app: **Settings → Account → Export My Data** downloads what your nest holds for you, your mail included, and **Export mailbox**, among the mail pages in Settings, takes your mailbox out in standard formats to move it to another mail service.
- A version becomes a public release once it passes acceptance, or once the project accepts what it did not pass as known issues of the release, as it did for the first of them, 0.1.6; until then a version's downloads are pre-releases.
