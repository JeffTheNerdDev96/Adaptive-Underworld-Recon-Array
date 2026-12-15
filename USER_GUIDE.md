# A.U.R.A. — User Guide

This guide covers Adaptive Underworld Recon Array (A.U.R.A.) Standard Edition, Beta 2 (`v1.0.0-beta-2`). The [screenshot gallery](README.md#screenshots) uses fictional data to illustrate the controls.

A.U.R.A. reads EVE log files and text you paste. It does not connect to EVE, read game memory, or send input to the game. The only network connections are the XMPP and Mumble servers you connect to yourself.

---

## Requirements

- Windows, Linux, or macOS. Build and install steps are in [README.md](README.md).
- To use log monitoring, enable logging in the EVE client. A.U.R.A. reads:
  - Chat logs: `<EVE Logs Directory>/Chatlogs/`
  - Gamelogs: `<EVE Logs Directory>/Gamelogs/`

**Extra requirements on Linux**

| Feature | Needs |
| :--- | :--- |
| **Paste Clipboard** and clipboard fallback for **Parse Scan** | One of `wl-paste`, `xclip`, or `xsel`. You can also paste directly into the input box. |
| Desktop notifications | `notify-send` |
| Global push-to-talk key | An X11 session. It may not work on Wayland. `Mouse4` and `Mouse5` are not supported on Linux. |
| File dialogs (Browse, Save, Load) | `xdg-desktop-portal` |

macOS uses `pbpaste` and `osascript`, which are built in.

---

## First-Time Setup

1. Launch A.U.R.A. If you built from source, run `cargo run --release` from the crate folder.
2. Click **Settings** in the top bar.
3. Check **EVE Logs Directory**. On Windows it defaults to `Documents\EVE\logs`. On Linux it also checks Steam Proton, Flatpak Steam, and Lutris/Wine locations.
4. Set **Intel TTL (minutes)** and **Alert Hops**, then click **Save Settings**.

### Reading the Beta 2 interface

The top bar shows UTC, system, security status and region. On wider windows, **RADAR** and **COMBAT** each show **LIVE** in green or **OFF** with an amber ring. These indicators tell you whether the app is watching logs. A quiet feed can still be live.

The selected tab is solid crimson. In smaller windows, look for **Fleets** for Composition and **Tools** for Utilities. At the narrowest widths only icons remain. Hover over a tab to see its full name.

The horizon, rift and instrument rings are decorative. They require no internet connection. Use the watcher labels for monitoring status and the report rows for actual activity. See [Radar standby](docs/assets/standby.png), [Combat with an empty feed](docs/assets/combat-empty.png), [D-Scan before a paste](docs/assets/scan-empty.png) and [VOIP before messages arrive](docs/assets/voice-empty.png).

The footer shows the app version, author, GitHub link and **Report a bug**.

Dim italic text is a hint. It disappears when you type. Long pastes scroll inside the editor so the controls below stay accessible.

Log monitoring is off when the app starts. Turn it on in the Live Intel Radar tab and the Combat Threat HUD tab each time you start the app.

---

## Settings

Open **Settings** in the top bar. The [Settings window](docs/assets/settings.png) groups controls under **Logs & Channels**, **Alerts & Filters**, and **Display & Push to Talk**. Scroll through the groups and click **Save Settings** at the bottom.

| Setting | Default | Range / Options | Purpose |
| :--- | :--- | :--- | :--- |
| EVE Logs Directory | Auto-detected | Any folder | Folder that contains `Chatlogs/` and `Gamelogs/` |
| Intel TTL (minutes) | 15 | 1–120 | How long an intel report stays active |
| Alert Hops | 5 | 0–20 | Jump range for hostile alerts (same as Alert Range in Radar Options) |
| Multibox Clients | 4 | 1–32 | Maximum number of EVE clients (gamelogs) monitored at once |
| Channel Filter | Intel Channels | See Radar Options | Which chat channels feed the radar |
| Character | `Auto` | Character name, or `Auto` | Which character the radar tracks. `Auto` uses logs from multiple characters, subject to the multibox limit. |
| Custom Keywords | `imperium, delve, horde, frt, winter, init, brave, snuff, standing, dock, recon, defense, scout, pvp` | Comma-separated | Channel-name keywords |
| Alert Min Level | ELEVATED | LOW, ELEVATED, HIGH, CRITICAL | Lowest threat level that triggers an alert |
| Debounce (s) | 20 | 0–120 | Minimum time before the same alert can repeat |
| In-Range Only | Off | On / Off | Hide reports known to be beyond Alert Hops |
| Hide CLR | Off | On / Off | Hide "system clear" reports |
| Audio Alert Chimes | On | On / Off | Play alert sounds |
| Alert Volume | 75% | 0–100% | Alert sound volume. **Test Chime** plays a sample. |
| Desktop Notifications | On | On / Off | Show operating system notifications |
| Auto-Scale to Window | On | On / Off | Scales the interface to the window size. UI Scale then acts as a multiplier. |
| UI Scale | 1.0 | 0.75–1.75 | Interface scaling multiplier |
| Global VOIP PTT Key | RightCtrl | See [VOIP](#voip) | Hotkey for push-to-talk |

Some settings are saved as soon as you change them: Ansiblex bridges, and the VOIP transmit mode, VAD threshold, volume sliders, and PTT key. Radar Options are saved when you click **Done**. The Map **Avoid** list is stored when you plot a route and is written to disk the next time settings are saved or the app closes. The interface frame rate is capped at 144 Hz so high refresh rate monitors stay smooth without excessive CPU or GPU usage.

---

## Alerts

An alert plays a chime, shows an operating system notification, and shows a banner in the top-right corner of the app. Chime and notification can be turned off in Settings.

**Intel alerts.** A new intel report triggers an alert when all of these are true:

- The report is not a "clear" report.
- Its threat level is at or above **Alert Min Level**.
- Your current system is known, and the report is within **Alert Hops** of it.

**XMPP alerts.** A broadcast ping triggers an alert if it is classified as **CTA**, **STRATOP**, or **FORMUP**. Pings classified as INTEL, NORMAL, or STAND DOWN do not.

**Debounce.** The same alert is not repeated within the **Debounce** time.

---

## Your Current System

A.U.R.A. sets your system from `EVE System` lines in the chat logs (such as "Channel changed to Local") and from jump messages in the gamelogs. Messages from other players cannot change it.

When your system changes:

- The **Map** tab re-centers on the new system.
- If **Auto-Track Local** is on in the **Anokis** tab, the jump is added to the chain.

To set the system by hand, use **Pilot System** in Radar Options.

---

## Live Intel Radar

[Live Intel Radar screenshot](docs/assets/live-intel-radar.png) · [Radar Options screenshot](docs/assets/radar-options.png) · [Compact Radar screenshot](docs/assets/radar-compact.png)

Choose **Start watching logs** to switch from amber **STANDBY** to green **ACTIVE**. Choose **Stop watching logs** to pause. The Combat watcher runs independently.

When monitoring is on, A.U.R.A.:

- Reads chat logs for the channels allowed by the Channel Filter.
- Reads gamelogs to track your system and jumps.
- Classifies each report as CLEAR, LOW, ELEVATED, HIGH, or CRITICAL, based on keywords and counts.
- Removes reports after the **Intel TTL**.

**Reading the feed.** Each row shows the time, threat, system, range, hostile count and report. Wider windows also show the channel.

- Range is `LOCAL` (your system), `Nj` (N jumps away), or `?` (distance unknown).
- Reports outside **Alert Hops** are dimmed.
- Hover over a row for the reporter, ship classes, flags and full message. Click a system name to open it on the **Map** tab.
- Select the rest of a row or a node to inspect the latest matching report for that system. The local network shows direct stargate neighbors. Gray nodes can mean no matching intel. **Hide network** expands the feed. Small windows stack the chart below the feed or hide it when space is limited.

**Top bar controls**

- **Feed Filter**: All Activity, LOW & Above, ELEVATED & Above, HIGH & CRITICAL, or CRITICAL Only.
- **⚙ Radar Options**: opens the options window.

**Bottom bar controls**

- **Clear Feed**: removes all entries.
- **Test Threat Ping**: adds a sample report in your current system.

**Radar Options**

- Use **Browse…** to choose the EVE logs directory.
- **Channel Filter**: Intel Channels, Custom Channel Keywords, All Channels, Alliance Only, Corp Only, or Local Only.
- **Custom channel keywords**: a comma-separated list of channel-name keywords.
- **Multibox Clients**: maximum number of gamelogs tracked at once.
- **Character Tracker**: **Auto (All)**, or one of the characters found in the logs.
- **Pilot System**: your current system. Edit it to set your location by hand.
- **Alert Range (jumps)** (0–20), **Min Alert Level**, **Debounce (s)**, and **Intel TTL (min)**.
- **Audio alert chimes**, **Desktop threat alerts**, **Show in-range only**, and **Hide System Clear (CLR)**.
- **Manual Intel Line** and **Ingest**: paste one intel line to add it to the feed.
- **Done** saves the settings and closes the window. It stays visible while you scroll.

---

## Combat Threat HUD

[Combat Threat HUD screenshot](docs/assets/combat-hud.png)

Click **Start watching logs** in Combat Threat HUD to monitor gamelogs. Click **Stop watching logs** to pause.

**Top bar**

- The watcher shows amber **STANDBY** when paused and green **ACTIVE** while watching logs. A separate red **HOSTILE ENGAGEMENT** badge appears during combat.
- **IN DPS** and **OUT DPS**: damage per second over the last 10 seconds, and the peak.
- **Total**: total damage dealt and taken.
- **Rep** (10 seconds): remote repair received and applied, in HP/s.
- **Cap** (10 seconds): capacitor drained from you and by you, in GJ/s.
- A 60-second graph of incoming and outgoing DPS.

**Buttons**

- **RESET**: clears all combat data.
- **Export CSV**: saves the session to a CSV file.
- **SIMULATE**: loads sample combat lines.

**Panels**

- **Damage profile (60s)**: percentage of EM, Thermal, Kinetic, and Explosive damage.
- **Top hostile attackers**: pilot, hull, total damage, and 60-second DPS.
- **Incoming EWAR (15s)**: attacker, ship, type, intensity, and age.
- **Live event stream**: the last 120 events with time, direction, amount, source or target, weapon, type, and quality.

**Parse Line** parses one pasted gamelog line. It works without monitoring.

---

## D-Scan

[D-Scan screenshot](docs/assets/dscan-tool.png)

1. In EVE, open the Directional Scanner, then press `Ctrl+A` and `Ctrl+C`.
2. Paste into the input box, or click **📋 Paste Clipboard**.

The scan is analyzed as you paste or edit. **⚡ Analyze D-Scan** analyzes input that has changed.

**Results**

- A verdict: CLEAR, YELLOW (active hostiles), AMBER (EWAR or fleet threat), RED (high combat or tackle threat), or CRITICAL (capital or titan threat).
- **Total Hostiles** counts recognized ships in the input. It does not check standings.
- Range brackets: `Point <=20km`, `Grid` (20–150 km), and `Off-Grid` (over 150 km).
- The closest ship.
- Warnings for combat probes, bubbles, cynos, and Upwell structures.
- A table by ship class with threat, count, closest distance, and ship names with quantities.

**Buttons**

- **Clear**: removes the input and results.
- **Save Snapshot Baseline**: stores the current scan as the baseline.
- **Send to Hostile Comp ->**: sends the scan to the Composition tab. It appears when ships were found.
- **Copy Breakdown**: copies the class table as text, in the form `Class : Count : Ships`.

**Snapshot Diff.** Save a baseline, then paste a new scan to compare it. Without a saved baseline, the tab compares changed input with the previous scan if it contained ships.

The result lists **ARRIVED** and **DEPARTED** ships and the time difference.

---

## Composition

[Composition screenshot](docs/assets/comp-tool.png)

- Paste your fleet into the left box. Use the fleet window, the overview, intel lines, or a plain list.
- Paste the hostile D-Scan, overview, or intel lines into the right box.

The comparison updates as you type. **Tactical breakdown** on the left and **Engagement assessment** on the right share the available space. Scroll within a panel when its results overflow. **Auto-Analyze Matchup** runs it again.

**Results**

- Hull count and unmatched lines for each side, and the detected doctrine, if any.
- A table with friendly count, enemy count, and difference for each role: Mainline DPS, Logistics, Strategic Cruisers (T3C), Interdictors / Tackle, T2 Recons / EWAR, Covert Ops / Bombers, Capitals / Supers, and Support / Other.
- A verdict, tactical notes, and a **Recommended Primary Order**.

These are estimates based on hull type. Check the fleet yourself before you act.

---

## Map

[Map screenshot](docs/assets/map-tool.png)

**Controls**

- **Go** or Enter: centers the map on the system you type in the search box. Use a system name or ID.
- **Fit view**: resets the zoom and pan to show the whole graph.
- **Hops**: how many jumps around the center to draw (1–5). The local view is capped at 250 systems; route systems can extend it.
- Drag to pan. Scroll to zoom.
- Click a system to select it. The **SYSTEM INTEL** card shows its name, security, region, distance from the center, and any active intel.

Clicking a system does not re-center the map. Use **Go** for that. The map also re-centers automatically when your system changes.

**Route planner**

| Field | Use |
| :--- | :--- |
| Origin | Start system. It is the same as the map center. |
| Destination | End system. |
| Avoid | Comma-separated systems to avoid, such as `Tama, Rancer`. Remembered between sessions. |
| Short | Fewest jumps. |
| Safer | Allows low-sec and null-sec, but strongly prefers high-sec. |
| HS | Requires high-sec for intermediate systems. The origin and destination can be in low-sec or null-sec. |
| Avoid active intel hostiles | Adds systems with active threats to the Avoid list for this route. |

The Avoid list does not exclude your origin or destination.

- **Plot Route** calculates the route. The summary shows the jump count, the number of high-sec, low-sec, and null-sec systems, and the lowest and average security.
- Each hop shows system security rounded to one decimal place. A **?** means the rating is unavailable.
- **Clear** removes the route and the destination. It does not clear the Avoid list.
- Click a system in the hop list to select it.

**Ansiblex Jump Bridges.** Enter **From** and **To**, then click **+**. Click **×** to remove a bridge. Bridges work in both directions in route calculations and are saved.

**Legend.** Gold ring: origin. White ring: destination. Purple: route. Cyan line: Ansiblex bridge. Star: active intel threat, colored by threat level.

---

## Anokis (Wormhole Chains)

[Anokis screenshot](docs/assets/wh-tool.png)

New and reset chains start empty. Choose **Set Home**, load a saved chain, or enable **Auto-Track Local** to use the first detected system as Home.

Anokis tracks a wormhole chain: systems, links, mass, lifetime, statics, weather, and signatures.

**Top bar**

- **Home** field and class list, then **Set Home**: sets your home system. The existing chain is kept.
- **Auto-Track Local**: adds systems to the chain when you jump, based on your detected system.
- **Clear Expired (n)**: removes expired links. It appears only when there are expired links.
- **Remove Link**: removes the selected system and its link.
- **Load** and **Save**: read and write the chain as a JSON file. You choose the location.
- **Reset**: erases the whole chain immediately, with no confirmation. Save first if you need the chain.

**Adding a system.** Select the parent system in the graph. Enter the new system name, the wormhole type (for example `K162`), its class, and a lifetime preset. Then click **+ Add Link**.

**Graph.** Drag to pan. Scroll to zoom. Click a system to select it. **Reset View** resets the pan and zoom. Link colors show mass and lifetime state. The line below the graph shows the number of systems, links, and end-of-life links, and any exits to high-sec, low-sec, or null-sec.

**Selected system.** The right panel shows the class, weather effect, statics, and a link summary: wormhole type, maximum mass, maximum jump mass, mass used, and percent left.

- **Roll: +20M, +100M, +200M, +300M**: logs the mass of a ship that passed through. Hover over a button to see what it stands for. The mass state updates as the total grows.
- **Reset** (next to the roll buttons): sets the used mass of this link back to zero.
- Two lists set the **mass state** (Fresh, Reduced, Crit, Verge of Collapse) and the **lifetime state** (Stable, EOL, Critical, No Timer) by hand.
- A notes field for the system.

**Cosmic signatures**

- **Parse Scan**: reads probe scanner rows from the box. If the box is empty, it reads the clipboard.
- Manual entry: signature ID, group, and name, then **+**.
- The filter list shows All, Wormhole, Data, Relic, Gas, or Combat signatures. **×** removes one.

---

## Utilities

[Cargo valuation](docs/assets/utilities-tool.png) &middot; [Killmail and EFT preview](docs/assets/killmail-example.png)

The copper outline marks the active tool below the crimson Utilities tab. Smaller windows use **Cargo**, **Refining**, **Mining**, **Killmail**, **PI** and **Prices**. Hover over an icon for the full name.

| Sub-tab | How to use it |
| :--- | :--- |
| **Cargo & Loot Valuation** | Paste inventory, cargo, or loot. Results update as you paste. **Appraise Cargo** runs it again. The result shows total ISK, volume, and a recommended hauler. Prices resolve against the bundled baseline and mineral prices and the bundled Jita market price snapshot. Only items with no bundled price show as "Unpriced". **Estimate Unknown Tiers** prices those remaining items with a fallback estimate. |
| **Reprocessing & Refining** | Pick an ore, or type its name (including `Compressed ...` names). Enter units, yield %, and tax %, then click **Calculate**. The result shows the minerals produced, gross value, tax, and net value. It also shows whether refining beats selling the raw ore. |
| **Survey Scan & Mining Ledger** | Left side: enter m³ per cycle, cycle time, and number of lasers, paste survey results, and click **Analyze Survey**. It shows total volume, m³/hr, time to clear, and cycles per rock. Right side: a live ledger of mining cycles read from your gamelogs. It fills only while gamelog monitoring is on in the Combat tab. **Reset Ledger** clears it. |
| **Killmail Importer & EFT** | Paste a killmail. It parses as you paste. **Parse Killmail** runs it again. The read-only EFT preview appears alongside the input. The summary below shows victim, ship, system, value and damage. Use **Copy EFT** to copy the fit or **Open in Fitting** to edit it. |
| **Planetary Industry (PI)** | Pick a commodity and enter daily units and POCO tax %. The result shows output volume, export tax, import tax, and the P0 to P4 inputs required. |
| **Item & Price Index** | Search the built-in baseline, mineral, and Jita snapshot prices. |

**Killmail quantities** - The importer reads counts in tab-separated columns, after multiple spaces, or after `, Qty:`. The [EFT preview](docs/assets/killmail-example.png) lists one line per fitted module and groups drones into stacks such as `Hobgoblin II x2`. Cargo stays out of the fit. Check unusual module counts manually. A single row with more than eight copies falls back to one module.

All prices are bundled baseline and Jita snapshot values from the built-in data; they are not live market prices. The Jita snapshot was captured on 2026-12-12.

---

## Fitting

[Fitting screenshot](docs/assets/fitting-tool.png) · [EFT editor screenshot](docs/assets/fitting-eft.png) · [Fitting breakdown screenshot](docs/assets/fitting-breakdown.png)

The first time you open the tab, it loads the Dogma data. This can take a moment. The tab starts empty, with no preloaded sample ship or fit and a blank EFT import/export box. Choose a hull or open **EFT text** to paste or import a fit. In a narrow window, switch between **Stats & library** and **Show modules** to change the sidebar.

A blank hull has no legality verdict. An unrecognized hull name still triggers a warning. The ship picker searches the bundled ship catalog. The module browser has 4,065 entries. The fitting engine uses a separate Dogma dataset; see [Embedded Data](DEVELOPER.md#embedded-data).

**Choosing a ship.** Type in the **SHIP** box, or open the list. The list shows the first 120 matches.

**Fitting a module**

1. Search the **MARKET / MODULES** list. Use the slot filter to narrow it. The list shows at most 250 entries, or 400 when you search.
2. Click a module to select it. Hover for details.
3. Fit it with one of these: double-click it, click **Fit to next empty slot**, or click **+ Empty slot** in the rack.

If the ship has no room, a "Fitting Limit Reached" window explains why.

**Changing a fitted module**

- **Left-click a fitted module to remove it.**
- Right-click for a menu: **Load Charge / Ammo**, **Unload Charge**, **Overheat Module** or **Stop Overheat**, **Online (Inactive)** or **Activate Module (Active)**, **Offline Module** or **Online Module**, and **Remove Module**.
- Hover over a module for its CPU, powergrid, calibration, capacitor, range, and DPS.

**Drones and cargo.** In the **DRONES** column, type in **Search drone...** and pick a real drone from the dropdown (for example `Hobgoblin II`), set the quantity, then click **+ Add Drone**. The dropdown lists real CCP SDE drones, matches their canonical names, merges duplicate stacks, and includes the drones' DPS in the damage breakdown; unknown names show an inline error. Cargo is still free text: type a name and click **+ Cargo**, adding a quantity with ` x` when needed (for example `Nanite Repair Paste x50`). Click **×** to remove an entry.

**Settings for the fit**

- The skills list sets all skills to **All V**, **All IV**, or **All 0**.
- **Implants**: None, a High-grade, Mid-grade, or Low-grade set (Amulet, Nirvana, Crystal, Asklepian, Snake, or Nomad), or Genolution Core Augmentation.
- **Boosters**: Use **Add Booster...** to select from every booster available in standard booster slots 1, 2, 3, and 11 (including families such as Blue Pill, Exile, Mindflood, X-Instinct, Drop, Frentix, Sooth Sayer, Crash, Antipharmakon, Quafe, and Agency), grouped by slot. Multiple boosters can be added, and each selected booster appears as a removable row (**×**).
- **Weather**: None, Wolf-Rayet, Pulsar, Magnetar, Black Hole, Cataclysmic Variable, or Red Giant. A second list sets the wormhole class (C1–C6).

**Output**

- The CPU, powergrid and calibration meters show used and available capacity. Each segment represents 5% of capacity. Cyan means below 90%, amber means 90% through 100%, and red means over capacity. Read the numbers above each bar to see exactly how far over the limit you are.
- The first row shows omni EHP, lowest EHP against a single damage type, DPS and tank in EHP/s.
- Compare raw HP (lavender) and EHP (green) across shield, armor and hull. The four resistance colors identify damage types regardless of percentage. EM is cyan, thermal orange, kinetic gray and explosive red.
- Below the fitted modules, the amber volley row shows damage contributions, the cyan tank row separates active and passive repairs, and the green drone row shows active drones, bandwidth and bay space.
- Capacitor: stable, or time until empty.
- Speed, align time, warp speed, signature radius, lock range, and scan resolution.
- Warnings when the fit breaks a rule. Otherwise "Fit legal" and the free CPU and powergrid.
- **Est. Cost** from the baseline prices.

**EFT and files**

Choose **EFT text** to open the full-width editor. Long fits scroll inside the text area. **Back to fit** closes the editor without applying changes.

- **Import**: loads the EFT text in the box (up to 1 MiB).
- **Export**: writes EFT text to the box and copies it to the clipboard.
- **Open .txt** and **Save .txt**: read and write a fit file.

**Comparing fits.** **Pin A/B** saves the current fit as the baseline. The tab then shows the change in EHP, DPS, speed, and cost against it. **Clear A/B** removes the baseline.

**Saved fits.** **Save Fit** adds the fit to the library. Click an entry to load it. Click **×** to delete it.

---

## XMPP

[XMPP screenshot](docs/assets/xmpp-tool.png)

The XMPP tab connects to an alliance XMPP server.

**Connect**

1. Enter your JID (`pilot@example.com`) and password.
2. Leave **Host** blank to use the domain from your JID. Enter a host only if the server runs on a different address.
3. Use the port and TLS mode provided by your server. The defaults are `5222` for STARTTLS and `5223` for Direct TLS. Port `5223` always uses Direct TLS.
4. Click **Connect**.

The password field is cleared when you click **Connect**. Enter it again to reconnect later.

The password is sent only after TLS is established. In STARTTLS mode, the connection fails if the server does not offer STARTTLS. **Allow Self-Signed TLS** disables certificate trust validation on connections made while the box is checked. The setting is not saved when you close A.U.R.A.

**Reconnect.** If the connection drops, A.U.R.A. retries after 1, 2, 4, 8, and then every 15 seconds. It does not retry after a TLS failure or a failed login.

**Rooms and contacts**

- Enter a room in the box and click **Join**. A name without `@` is joined as `name@conference.<your JID domain>`.
- The channel list shows joined rooms with unread counts, bookmarked rooms marked **★ ... (join)**, a **Server Room Directory**, and your contacts with presence. Click an entry to join a room or open a chat.
- **↻ Directory** refreshes the room list.
- **×** next to a joined room leaves it.
- Click a contact to open a direct chat.
- When a direct message arrives while you view another stream, it appears as a notice with **Open Direct Chat**.
- The filter box searches rooms and contacts.

**Sending.** Type in the message box and press Enter or click **Send**. In **All Streams**, a message goes to the first room you joined.

**Pings.** Messages are tagged **STAND DOWN**, **CTA**, **STRATOP**, **FORMUP**, **INTEL**, or **NORMAL**. A broadcast ping can show these items:

- **FC** and **Doctrine** text.
- **📍 Staging: system**: opens the system on the Map tab.
- **Comms: channel**: opens the VOIP tab and attempts to join that channel if you are already connected to Mumble.
- **🔗 PAP Link**: opens the link in your browser.

**Other buttons.** **Simulate Ping** adds a sample ping. **Clear View** hides the current messages from the view. They are kept in memory. **Disconnect** ends the session.

---

## VOIP

[VOIP screenshot](docs/assets/voip-tool.png)

The VOIP tab is a built-in Mumble client.

**Connect**

1. Enter **Host**, **Port** (default `64738`), and **Pilot** (your username). **Password** is optional.
2. **Tokens**: optional ACL tokens, separated by commas.
3. **Channel**: optional channel path to join automatically, such as `Fleet 1 / Alpha`. Leave blank for the root channel.
4. **Allow Self-Signed TLS** disables certificate trust validation on connections made while the box is checked. The setting is not saved when you close A.U.R.A.
5. Click **Connect**.

Connections use TLS. The password and tokens are cleared from the fields when you click **Connect**.

**Channels.** Double-click a channel, or click **Join**, to move to it. Users are listed under their channel and marked **[MUTE]** or **[DEAF]** when they are.

**Transmit modes** (**TX Mode**)

- **Push-to-Talk (PTT)**: transmit while you hold the **Hold to Talk** button or the PTT key.
- **Voice Activity (VAD)**: transmit when your microphone level passes the threshold. Set the threshold with the **VAD** slider.
- **Open Mic**: transmit whenever you are not muted or deafened.

**PTT key.** Choose it in this tab or in Settings: `None (UI Button Only)`, `RightCtrl` (default), `LeftAlt`, `CapsLock`, `V`, `F13`, `Mouse4 (XButton1)`, or `Mouse5 (XButton2)`. The key works while you are on another tab and while EVE has focus. It works only while you are connected and **TX Mode** is PTT. A.U.R.A. checks only the state of the key you chose. On Linux it needs X11 and may not work on Wayland. The mouse buttons are not supported on Linux.

**Other controls**

- **Mute** and **Deafen** apply to your Mumble session.
- **In** and **Out** sliders set microphone and speaker volume (0–100%).
- **Mic** and **Spk** bars show the live input and output levels.
- Two lists choose the input and output audio device. **↻** rescans devices.
- **Channel Text**: type and press Enter or click **Send** to message your current channel. **Clear View** deletes the messages shown.
- **Demo Msg** adds a sample message.

**TeamSpeak shortcut.** Prefer TeamSpeak? Click **Open in TeamSpeak...**, choose the client version, enter the server host, port (default `9987`), and an optional channel name or numeric ID, then click **Open TeamSpeak**. A.U.R.A. builds a `ts3server://`, `tsserver://`, or `teamspeak://` join link and hands it to the TeamSpeak client installed on your system. It does not connect to TeamSpeak or store server credentials. If no TeamSpeak client is installed or the URL handler is not registered, use **Copy Link** and paste it into TeamSpeak.

**Discord shortcut.** Click **Open Discord** to open `https://discord.com/` in your default web browser. A.U.R.A. does not connect to Discord or store Discord credentials.

## Links in Chat

In XMPP, **PAP Link** appears for broadcast pings with an HTTP or HTTPS PAP URL. In VOIP, HTTP and HTTPS URLs in channel text are clickable. These links open in your default browser.

---

## Data and Files

| File | Location (Windows default) | Contents |
| :--- | :--- | :--- |
| `aura_config.json` | `%APPDATA%\JeffTheNerdDev96\AURA\config\` | Settings, Map avoid list, Ansiblex bridges, and VOIP audio settings. No passwords or tokens. |
| `aura_saved_fits.json` | `%APPDATA%\JeffTheNerdDev96\AURA\config\` | Saved fits from the Fitting tab |
| `crash.log` | `%LOCALAPPDATA%\JeffTheNerdDev96\AURA\data\logs\` | Diagnostics. Rotates at 5 MiB. |
| Wormhole chain JSON | Location you choose | Chains saved from Anokis |
| Combat CSV | Location you choose | Sessions exported from the Combat tab |

On Linux and macOS, the standard folders for each platform are used.

Rotated logs older than 3 days are removed when the app starts. `crash.log` is not removed this way.

**Overrides**

- `AURA_PORTABLE=1`: stores config, data, and logs in `config/`, `data/`, and `logs/` next to the executable.
- `AURA_CONFIG_DIR`, `AURA_DATA_DIR`, `AURA_LOG_DIR`: set the folder for each file type.

---

## Troubleshooting

**The radar shows no reports.**

- Check that **EVE Logs Directory** contains `Chatlogs/` and `Gamelogs/`.
- Check that the log watcher shows **ACTIVE**.
- Check the Channel Filter. The default only reads channels whose names match the intel keywords.
- Check that the log file is a regular file. Symbolic links are skipped.
- Check that the log file is 256 MiB or smaller. Larger files are skipped.
- Use **Manual Intel Line** to test the parser.

**Reports show `?` for range, or no alerts fire.**

- Your system is not known yet. Set **Pilot System** in Radar Options, or wait for a Local channel or jump message in the logs.

**Gamelog events do not appear.**

- Check that the Combat Threat HUD button reads **Stop watching logs**.
- Paste a line into **Parse Line** to confirm the format is recognized.

**A paste or clipboard button does nothing (Linux).**

- Install `wl-clipboard`, `xclip`, or `xsel`. You can still paste with `Ctrl+V` into a text box.

**The XMPP or VOIP connection fails with a certificate error.**

- Check the server certificate. Use **Allow Self-Signed TLS** only for servers you trust.

**The XMPP connection fails with "Server did not advertise STARTTLS".**

- The server does not support encrypted login on that port. A.U.R.A. will not log in without TLS. Try **Direct TLS** on port `5223`, or ask the server admin.
