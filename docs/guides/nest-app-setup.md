# Set up a nest from the app — no terminal

> **This is the point-and-click path to a nest on the internet.** You enter a
> handle, pick a server size, and click through — the app creates the server,
> installs Fauna on it, publishes the DNS, fetches a real certificate, and signs
> you in as the owner. **No terminal, no Docker, no SSH, and no claim code to
> type.**
>
> **The server is yours, in your own account, and you pay for it directly.** You
> open an account with a cloud provider, and the app uses a token you give it to
> create the server there on your behalf. Your provider bills you, at their
> normal prices. Fauna does not host your server, does not resell anything, and never sees your card — it only drives the provider's controls for you.
>
> It sits alongside two other ways to get a nest:
>
> - *[Join or claim a nest from the app](getting-started.md)* — your first run,
>   when someone else (or a box you already installed) is waiting for you.
> - *[Set up a nest on the internet by hand](nest-internet-setup.md)* — the same server, but you create the box and run the Docker commands yourself. It suits people who want to see every step; this in-app path is the easy one.
>
> You need **your own domain** (bring one, or buy it inside the app) and a
> **cloud-server account** to build in. Everything else is automatic.

---

## What you're building

```
                the internet
 ┌─────────────────────────────────────────┐
 │  YOUR SERVER, IN YOUR OWN CLOUD ACCOUNT  │
 │  — created for you by the app            │
 │                                          │
 │   • the Fauna app, at                    │
 │     https://example.com/app/             │
 │   • posts, messages, files, calendar     │
 │   • email @example.com (optional)        │
 │   • a real TLS certificate, automatic    │
 └─────────────────────────────────────────┘
        ▲ phones, laptops — anywhere
```

The result is the same Fauna server as the [hand-built internet nest](nest-internet-setup.md) — a full internet-facing Fauna server that is yours, with your content stored on it encrypted, apart from your profile and what you publish to everyone. The difference is in *how you get there* — the app does the creating, installing, claiming, and DNS instead of you — and in one piece of upkeep: a server the app builds also restarts itself when an operating-system update needs it — once no one is connected, or within a day at the latest.

## What you need

| You need | Notes |
|---|---|
| **A domain** | Bring one you already own, **or buy one inside the app** while you set up. |
| **A cloud-server account** | Your account with a cloud provider, where the box gets built and which **bills you directly** for it. You'll paste a **Read & Write API token** so the app can create the server on your behalf. (An OVH account takes three values instead of one token: an **Application key**, an **Application secret** and a **Consumer key**.) The app uses the token only while it builds your server and doesn't keep it for that; the finished nest never sees it. (If one token also manages your domain's DNS, as a Hetzner token can, the app keeps it as your DNS token, encrypted in your account, so it can keep your records up to date.) |
| **A DNS-provider token** *(optional)* | Hand the app a token for wherever your domain's DNS lives and it publishes every record for you. Don't want to? Choose **Manual** under **DNS** and paste a couple of records by hand at the end instead. |
| **The Fauna app** | A desktop, phone or terminal app. The steps below are the same on all of them, except that the Android app still lays out Step 2's page as a list, the web app can't connect a provider on that page yet, and Windows still asks for your providers on two older pages (Step 2 says how they differ). The web app is served by a nest, so you can only open it from a nest that is already running, and the build may not finish from it (see *Where this stands today*). |
| **A few minutes to build** | Most of it is waiting for the new server to start. Your domain's records can then take from seconds to a few hours to reach everyone — whether the app publishes them or you add them by hand — before the server answers at its own name. |

> There is **nothing to set up by hand, no server to log into, and no claim code
> to copy.** The app generates the box's one-time claim secret itself, plants it
> on the server as it builds, and uses it to make you the owner the moment the
> box comes online.

---

## How it works, in one breath

Enter your handle → connect your providers (or leave the DNS for later) → check the server choices and agree the price → watch it build → (paste a couple of DNS records, only if you deferred) → confirm how the nest connects, and whether to trust it → you're signed in as the admin. The app carries the whole thing.

## Step 1 — Enter your handle

Open the Fauna app and start setup as usual: create or import your identity,
then enter your **handle** as **`you@example.com`** — the name you want, at the domain you'll use.

When the app checks the handle and finds the domain has **no nest yet**, it
offers to build one for you and switches into the provisioning flow. **The
handle's domain becomes your server's identity** — its web address, its
certificate, and (if you turn it on) its email domain.

## Step 2 — Choose providers

The next page, **Choose providers**, is where you connect the companies that will
do the work. Nothing is bought or changed on it: that waits for the build page.

**The page is a table.** Each row is a provider, and the last row is
**Manual**. The columns are what this setup needs:

- **Domain** — registering `example.com`, when you're buying it.
- **DNS** — someone has to publish your domain's records.
- **Server** — the cloud provider that rents you the box.

Each cell holds at most one choice, and you choose one row per column: the row
you choose is who takes care of that column. A provider has no choice in a
column whose job it doesn't do — Hetzner, for example, has none under
**Domain**, because it doesn't register domains. Its other choices can't be
picked until you connect it, or while it can't take that column on; a choice
that can't be picked says why.

Under the table, one line per column says who covers it, or that it is still
open: *DNS: Hetzner*, *Server: Open*. While you're buying the domain, the
Domain line also shows the domain's price from the registrar that will buy
it: the first year and, where the registrar quotes it, the price each year
after that.

**Connecting a provider.** Beside each provider's name is a **Connect** button.
It opens that provider's own sign-in pop-up: a link to sign up, an **Open in
browser** button, a short help text and the fields for its API token (an OVH
account takes three values instead of one token: an **Application key**, an
**Application secret** and a **Consumer key**). Press **Connect** in the pop-up
and the app reads from that provider, in one go, what the setup needs — it
lists the domains your account holds, the server locations and sizes, and,
when you're buying, the registrar's price. When the check succeeds, the pop-up
closes by itself; if something is wrong, it stays open with the provider's own
message. A connected provider's button reads **Disconnect**, which lets go of
its token and uncovers whatever it covered.

**Buying the domain** is the **Domain** column. If the handle check found your
domain isn't registered yet, the app starts out buying it: the registrar you
choose under **Domain** buys it. Choose **Manual** there instead if you'd
rather bring the domain yourself. A domain someone already holds can't be
bought, so for a domain that's already registered **Manual** is chosen under
**Domain** and no registrar can be picked there. (Buying a name under a
two-part ending such as `.co.uk`? The check can't tell `co.uk` apart from a
domain someone holds, so the Domain column starts on **Manual**: choose the
registrar yourself.) If none of the registrars the app supports sells your
domain's ending, the page says so.

- **One provider for everything it can do.** Connect one company and it covers
  every column it can — its sign-in, entered once. Hetzner, for example, can run
  your DNS and rent you the server.
- **A domain you already have.** A provider can run DNS for it when your account
  there holds the domain; if it doesn't, its row says so, and it can still
  rent you the server.
- **A name under a domain you already have.** A handle like
  `you@box.example.com` puts the server on a subdomain of `example.com`: connect
  the provider that hosts `example.com`'s DNS, and the app publishes the
  server's records inside that zone. The Domain column starts on **Manual** here.
- **Buying the domain.** Connect a registrar — **Porkbun**, **Gandi**,
  **Namecheap**, **Spaceship** or **Cloudflare** — and choose it under
  **Domain**. Where the registrar needs a registration contact, press
  **Contact details** beside its name once it is connected: the pop-up opens
  again with the form, filled in from your account there where it can be;
  check it before you go on. The domain's DNS doesn't have to stay with
  the registrar: a domain you buy at Porkbun, Gandi, Namecheap or Spaceship can
  have its DNS at Hetzner or Cloudflare. Connect that provider too and choose
  it under **DNS**; when you press **Buy and set up**, the app sets up the
  domain's DNS there and points the domain at it.
  That change takes minutes to hours to reach everyone, and the build doesn't
  wait for it. A domain bought at Cloudflare keeps its DNS at Cloudflare.
- **One company for everything.** A company that implements the open *Fauna
  Bundled Provider API* can register your domain, host its DNS, **and** rent
  you the server — you sign up and pay once, with them. Press **Connect**
  beside **Provider API**, paste the address the company gave you, press **Sign
  in at the provider…** (your browser opens their page; you create the account
  and enter payment details *there* — the app never sees your card), then
  **Connect**. Fauna doesn't endorse or profit from any such company; the
  domain is registered in *your* name and you can move it, and the server, away
  at any time.
- **Manual.** Prefer to add your records by hand? Choose **Manual** under
  **DNS**: the app shows you the exact records to add once the server is built
  ("Almost ready", Step 5). This works when you're buying the domain too: the
  app registers it and leaves its DNS to you — add the records where the
  domain's DNS is managed, at the registrar unless you point it elsewhere.

**Continue** comes alive once every column is covered and any registration
contact a registrar needs is filled in; until then the line under the table
names what is still missing. It takes you straight to the build page.

*(On the Android app the page is still a list instead of a
table, for now: what this setup needs is shown
as lines at the top, with a **Buy domain** box beside them when your domain isn't registered yet;
you press a provider's row to open its sign-in, which stays open after **Connect** and holds the **Disconnect** button, and you press the row again to reopen it; and the manual row is named
**I will set DNS up later**. In the web app the page is a table too, but for now its **Manual** row is still named **I will set DNS up later** and a provider's **Connect** opens a pop-up with nothing in it that covers the page, so don't press it there: connect your providers from a desktop, phone or terminal app instead. On Windows the app still uses the older two pages here — one for your domain's
DNS, with a **Verify credentials** button and a **Set up later** button, and one to choose
your server — until it catches up with the other apps. On Windows, a domain you buy keeps its DNS at its registrar.)*

## Step 3 — Choose your server, on the build page

The build page shows what the run will charge, and above **Buy and set up**
every choice about the server, each already set to a sensible default — so the
shortest path is to connect your providers, press **Continue**, and press **Buy
and set up** (if you're buying the domain, first tick the box under its price,
Step 4). Change anything you like first:

- **Location** — a region of the provider that rents you the server, starting
  on its default. With OVH, each region of each of your OVH projects is one
  choice; with a single project, the list shows just the regions.
- **Size** — a short list of server sizes, each showing its CPU, memory, disk,
  and monthly price. The cheapest one that suits your email choice is picked
  for you. If changing the location or the email choice rules your size out,
  the cheapest one that suits is picked again; turning email off doesn't move
  you to a smaller size by itself.
- **Email — on or off.** One toggle, **Run mail on this box**, decides whether this box is set up for **full email** at your domain:
  - **On** (the default for a real domain) — the box is built with everything
    email needs, including a virus scanner and spam filter. Those need memory,
    so the size list only offers plans with **2 GB RAM or more**.
  - **Off** — a leaner, cheaper **social-only** box (posts, messages, files,
    calendar, federation — everything *except* email), which can run on the
    smallest **1 GB** size. **Note:** a social-only box can't add email later — the server would have to be set up again with email, on a plan with 2 GB or more — so leave email **on** if you might ever want it.
- **Updates.** Your server keeps itself up to date automatically; this choice
  decides which versions it follows:
  - **Stable** (the default) — released versions. Recommended.
  - **Test** — numbered releases being accepted by users before they become
    Stable. A release reaches Test first and moves to Stable once it has been
    verified and approved; if you want to try releases early, this is the
    channel. Until version 0.2 a Test server works only with apps of exactly the same version.
  - **Dev** — the newest development builds, before any checking, for people who build the apps from source. Until version 0.2 a Dev server works only with apps built from the same source. Expect breakage; pick it only for a server you are happy to rebuild.
- **SSH door — off unless you turn it on.** Fauna never needs a shell on your server, so by default the server has no SSH at all. If you want one anyway, switch on **Keep an SSH door to this server** and read the warning under it: the key is made on the device you're setting up from and Fauna keeps no copy, and the door admits only that key, from the address you set the server up from. When setup finishes, the app shows the command to connect, the address the door admits and the key's fingerprint; on a phone or in a browser, where the app can't put the key with your other SSH keys, it offers **Save the key file** once. The door reduces your server's security, changes made through it aren't supported and may be undone by updates, and it cannot be added later.

  A channel the app checks and finds no published build on says so in its own description. The choice starts on the first channel in the list that has a build your app can work with, or that the app could not check; if no channel qualifies, it stays on Stable. If the choice is on a channel the app found no build on — one you picked, or Stable when no channel qualifies — the setup stops before anything is bought and asks you to go back and choose another.

  You make the choice here, when the server is created, and can change it later on the admin area's **Nest** page (see the [admin tour](admin-tour.md#nest)).

Turning email on here builds the box for mail — the virus scanner and spam filter, and the memory they need — but it doesn't switch mail on by itself. Once you
claim the finished box with your real domain and confirm it's publicly
reachable (the default), the app turns email on for you automatically; see
"After it's up" below.

## Step 4 — Agree the price and watch it build

At the top of the build page, a short summary shows what you're about to be
charged — the domain's price for its first year (if you're buying one), with
the yearly price after that where the registrar quotes it, and the server's
monthly price — and it follows your choices as you change them. If you're
buying the domain, a box sits right under its price: tick it to accept the
price and authorize the charge on your registrar account. **Buy and set up**
stays switched off until you do, and the line under it says why.

Press **Buy and set up** and the app provisions everything, showing four steps
in order:

1. **Domain** — registers or verifies your domain and its DNS.
2. **Server** — creates the cloud server and installs Fauna on it.
3. **DNS** — publishes the records that point your domain at the new box.
4. **Online** — waits for the server to answer as a healthy Fauna nest, then
   signs you in to it as its owner.

Each step shows its progress, and transient hiccups (a slow provider, DNS still
settling) **retry on their own** — you don't have to babysit it. If a step ever
stops on a hard error, a **Retry** picks up where it left off; nothing already
built is redone or lost, and the choices above are shown again so you can change
them first. This usually takes a few minutes.

*(If you chose **Manual** under **DNS** in Step 2, the DNS and Online
steps are skipped here, and so is the Domain step unless you're buying the
domain, which it registers — there's no DNS for the app to write or check
yet. The box is still built; you finish the DNS in the next step.)*

## Step 5 — "Almost ready"

You reach the **"Almost ready"** screen in either of two situations, and it says
which one you are in.

**If you chose *Manual* under *DNS*,** it lists the exact DNS records to add at your
registrar — the apex and `mail` address records, plus `MX`, `SPF`, and `DMARC`.
Copy them in, and the app **keeps checking on its own**: as soon as your records
resolve and the fresh box answers, it finishes setup and signs you in
automatically.

**If setup was interrupted** — you closed the app, or it stopped, while your box
was being built — you come back to this same screen with no records to add and a
line telling you your server is starting. Nothing is lost and there is nothing
to type: the app remembers the box it was building, reaches it at its own
address rather than waiting for your domain to spread across the internet, and
signs you in the moment it answers.

Either way you can **close the app and come back later** — it picks up right
where it left off. (There's no email-signing DKIM record here on purpose: your
box generates that key itself after it boots, and you publish it from the app's
**DNS** page once it exists.)

**If your box is never going to answer** — the order failed before it was built,
or you deleted the box at your provider — the screen has a way out: **Use a
different nest**. It forgets the box the app was waiting for and takes you to the
handle page with the same identity you already made, so you can set up a new nest
or sign in to an existing one. If a box was built, the app does not delete it —
it stays at your provider until you remove it there. (The button is switched off
only for the moment the app is actually finishing setup on a box that has just
answered.)

## Step 6 — You're the owner

However you got here — the app finishing on its own or you pasting the last records — the result is the same: **you are your nest's admin, no claim code to type.** Two short questions come first. **Is this nest reachable from the internet?** is already answered **Public (internet-facing)** for a server like this one, so just press **Confirm** — or **Decide later**; you can change it any time in **Admin → Nest**. Then the app asks whether to trust the box (below). Once your domain's records have reached the internet — from seconds to a few hours, depending on your DNS provider — the box fetches a real TLS certificate for your domain from Let's Encrypt automatically — no
certbot, no configuration. Reload and you're on your own Fauna nest, reachable
from anywhere.

From that first moment, your content is stored encrypted on the box, apart from your profile and what you publish to everyone, which are public by design. Your nest sees what any server that delivers your messages must: who you're connected to — your contacts, whom you follow, the groups you're in — and when and how much you send. Beyond your profile, what you publish to everyone and the mail and messages your nest passes to and from email and other networks, what any machine may read is a permission you granted and can revoke in the app. A group may also choose to be a community room, which its home nest can read. And a link standing on a line of its own in a post or a message is fetched for its preview by the nest of each person who reads it, so that nest learns the link's address. And someone who can open one of your messages, or a post only some people can open, can attach its text to a report, which the admins it goes to can then read. The app asks **Trust this box?**: trusting it lets the box read your mail after it has arrived, to run its virus and spam checks on it again when those checks are updated (mail from outside your nest is checked once as it arrives, whatever you answer), and read your calendar for itself, and show the paid posts you publish on the web to the people who pay for them, if you already have paid tiers — a community labeler that reads your mail gets its own trust when you subscribe to it, and a calendar or mail app you connect works with its own password either way — and that trust renews itself while you use Fauna, so it doesn't quietly run out. Choose **Yes, trust this box** or **Not now**. Saying no changes nothing you have now: mail from outside your nest is still checked as it arrives, and only those later re-checks wait until you say yes. You can trust it later, or take the trust back at any time, from **Settings → Nests**, where every change is written down for you. (If the box runs nothing that would read your content, the app says there's nothing to decide yet.)

---

## After it's up

Everything from here is the same as any Fauna nest — all in the app, no config
files:

- **Finish and check DNS.** **Admin → DNS** lists every record your deployment
  wants, each with a live check that turns green when it's published. If you
  gave the app a DNS token it keeps them green for you; otherwise this is where
  you confirm your hand-added records.
- **Email.** If you built a mail-ready box, email is already on —
  claiming with a real domain while publicly reachable (the default) turns it
  on automatically, no switch to flip. Open **Settings → Connected apps** for the mailbox password the app generated for you — you can show or copy it there any time — then publish the records
  the **Admin → DNS** page now asks for (including the DKIM key your box has
  generated). `you@example.com` is a real, working email address — in your
  Fauna conversations and in any standard mail app. (Chose **Private**
  reachability instead? Email stays off: a private box runs no mail receiver of its own, so mail reaches it only through a public nest that relays for it. Once it has one, linking the two from an installed Fauna app sets your mail up here — see *[Link a home nest to an internet nest](nest-relay-setup.md)*.)
- **Back it up.** All of this nest's data lives on that one server, so keep a copy of your own data somewhere else too — *[Backup with Fauna](cloud-backup.md)* shows how. A snapshot of the whole server from your provider's control panel is yours to add as a second copy; Fauna neither takes nor restores it.

For a screen-by-screen map of everything you just unlocked, take
[the tour of the app](app-tour.md) and, for the owner's controls,
[the tour of the admin area](admin-tour.md).

## Setting up again on a domain you've used before

If a server you set up earlier is gone — you deleted it at your provider, say —
but your domain still points at it, start setup the same way and enter your
handle as before. The app finds no nest answering at your domain and says so:
if your server is only down, try again later; if it's gone and you hold the
domain, press **Continue** to set up a new nest there. The domain is kept, and
the new server is built as in the steps above.

If you connected the provider that runs your domain's DNS, setup brings your
domain's existing records to the new server instead of adding new ones beside
them, and the build page lists, above **Buy and set up**, every record setup
will publish and what it will do to each: keep it (it's already right),
add it, change it (showing the old value and the new one), or remove it (an
IPv6 address record that would otherwise send visitors to the old server).
Other text records, such as a site-verification record, are left alone. Mail
records count too: if your domain's mail goes to another mail service, setup
points those records at the new server instead, so check the list before you
press **Buy and set up**. If you chose **Manual** under **DNS**, nothing is
changed for you: replace the old records yourself with the ones the "Almost
ready" screen lists, and remove any IPv6 address record left at those names,
so visitors aren't sent to the old server.

## If something doesn't work

- **The build stalls on "Online" for a long while** — this step doesn't wait for DNS: the app reaches your new server by its address. The server may still be starting up; the app keeps retrying on its own, and if it stops with an error, press **Retry**. Building from the web app? A browser may not be able to finish this step — build from a desktop, phone or terminal app.
- **"Connect" fails on your cloud or DNS token** (on Windows,
  **Verify credentials**) — make sure you pasted it whole. Connecting only reads
  your account, so a read-only token connects too, and the build then stops
  when it first has to buy the domain, create the server or change your DNS:
  give the app a token with **write** permission.
- **Email doesn't arrive after you turn it on** — most providers block outbound
  port **25** on new accounts until you ask them to unblock it, and inbound mail
  needs your `MX` record green on the **Admin → DNS** page.
- **A provider won't connect in the web app** — for now no provider connects from the web app's **Choose providers** page; connect your providers from a desktop, phone or terminal app. (Even once it does, Cloudflare, Namecheap, Gandi, Spaceship and Vultr won't work from the web app.) The desktop, phone and terminal apps talk to every provider directly.

## Where this stands today

| Piece | Status |
|---|---|
| The whole in-app flow — handle, providers, server choices, live build progress, automatic claim, automatic TLS | **Available** — built into every Fauna app, and tested end to end against test servers. The Windows app still asks for your providers on its two older pages. From the web app the build may not finish (below). |
| The nest software itself | **Available** — released versions are published on the **Stable** channel, the first of them 0.1.6; a numbered release is published on the **Test** channel, and the **Dev** channel's development builds are published. |
| Buying a **server** inside the app | **Available** — Hetzner, DigitalOcean, Vultr, Linode and OVH. Hetzner is the most road-tested and the recommended default. |
| Buying a **domain** inside the app | **Available** — Porkbun, Gandi, Namecheap, Spaceship and Cloudflare. |
| Managed DNS (hand the app a token, it maintains every record) | **Available** — Cloudflare, Hetzner, Porkbun, Gandi, Namecheap, Spaceship. |
| A free **Fauna-hosted address** (no domain of your own at all) | **Not offered** — you bring or buy a domain. |
| Setting up from the **web app** | A browser cannot trust a brand-new server the way the other apps can, so from the web app the build may not finish; build it from a desktop, phone or terminal app. For now no provider connects from the web app's **Choose providers** page either, and even once one does, Cloudflare, Namecheap, Gandi and Spaceship (DNS and domain purchase) and Vultr (server) won't work from the web app. |
| Packaged app releases | **Available** — the project's [releases page](https://github.com/faunasocial/fauna/releases) carries downloads of the macOS, Windows, Linux and terminal apps; the Android app is in Google Play's invitation-only testing, the web app a nest run from Fauna's container image serves itself needs no install, and the iOS app is built from source. |
