# 006 · App shell and design system

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-20 |

## 1. Purpose

This document defines how FireCraft looks and behaves as a whole: the window layout, navigation,
themes, the design tokens and components every screen is built from, how the layout adapts to size,
keyboard use and accessibility. The service specifications (007 to 010) describe *what* their
screens contain; this document defines *what they are made of*.

## 2. Design direction

FireCraft is a tool people keep open all day next to their editor. It should feel calm, dense
without being cramped, and unmistakably fast.

- **Calm surfaces, one warm accent.** Slate panels on Coal (dark) and Snow panels on white (light).
  A single gold accent marks the primary action and the current selection. Color is otherwise
  reserved for meaning: environment, status, data type.
- **Data first.** Content takes the space; chrome recedes. Controls appear where the pointer or
  focus is.
- **A sans for the interface, a monospace for data.** Paths, IDs and code are set apart, so the eye
  can tell interface from data at a glance. Titles have a typeface of their own.
- **Motion with a purpose.** Short transitions show where something came from or went. Nothing
  animates for decoration.
- **The same in both themes.** Light and dark are designed together and tested together.

The identity these rest on is the [brand kit](../../brand/README.md): its guidelines give the logo,
the icon, the named colors, the typefaces, the shape of a button and the voice. Section 6 turns them
into tokens. Interface text follows the guidelines' voice: it names the project, the action and its
effect, uses sentence case, and keeps the spelling of IDs, collection names and code.

## 3. The shell

```text
┌────────────────────────────────────────────────────────────────────────────────────┐
│ ≡  ▣ acme-shop · PRODUCTION ▾      ⌕ Search or run a command…  ⌘K     ⟳ 2   ◷   ⚙  │  Top bar
├────┬──────────────────────┬──────────────────────────────────────────┬─────────────┤
│ 🗄 │ COLLECTIONS        + │ orders ×   users ×   orders/8Hq… ×     + │ INSPECTOR   │
│ 👤 │ ▸ orders             │──────────────────────────────────────────│ orders/8Hq… │
│ 📁 │ ▸ products           │ where status == "paid"   order by …  ▶   │             │
│ 🌳 │ ▾ users              │──────────────────────────────────────────│ Fields JSON │
│    │   ▸ {uid}/sessions   │ ID        status   total   createdAt     │ status paid │
│    │ SAVED QUERIES        │ 8Hq…      paid     42.50   2026-12-18…   │ total 42.50 │
│    │ ★ Unpaid this week   │ 9Kz…      paid     18.00   2026-12-18…   │ …           │
│ ⟳  │                      │ …                                        │             │
│ ◷  │                      │                                          │             │
│ ⚙  │                      │ 50 of ~1,240 · Load more                 │             │
├────┴──────────────────────┴──────────────────────────────────────────┴─────────────┤
│ ● PRODUCTION  🔒 read-only   reads 1,290 · writes 0 · deletes 0        1 job running │  Status bar
└────────────────────────────────────────────────────────────────────────────────────┘
 Rail   Navigator               Workspace (tabs and splits)               Inspector
```

| Region | Holds |
| --- | --- |
| **Top bar** | App menu, connection switcher with environment tag, command field and global search, job indicator, notification center, activity log, settings |
| **Rail** | One icon per service of the active connection (Firestore, Authentication, Storage, Realtime Database); below them Jobs, Activity and Settings |
| **Navigator** | The resource tree of the selected service, and saved items for it |
| **Workspace** | Tabs, optionally split into panes. Each tab is one view of one resource of one connection |
| **Inspector** | Details of the current selection |
| **Status bar** | Environment, read-only lock, session cost meter, job summary, network state |

Each region shows only what exists at a stage, and never a control that does nothing. In M0 the top
bar holds the app menu, the product name and the buttons that show or hide the navigator and the
inspector; the rail holds Home, which is the start screen, and Settings; the navigator and the
inspector say that there is nothing to show yet; and the status bar says that there is no
connection. From M1 Home lists the user's projects (UX-360).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-001 | The shell MUST consist of the regions above. Service screens place their content in the navigator, workspace and inspector; they do not create window chrome of their own. | M0 | UI |
| UX-002 | The navigator and inspector MUST be resizable by dragging, collapsible by shortcut and by button, and MUST remember their size and state per breakpoint class: for the session in M0, and across restarts once the store exists (M1). | M0 | UI |
| UX-003 | The connection switcher MUST list all connections in the user's groups and order (CON-061), show each one's environment tag and lock state, and offer search when there are more than eight. | M1 | UI |
| UX-004 | Every tab MUST show which connection it belongs to and that connection's environment tag (stripe, icon and tooltip). Tabs of different connections can sit side by side. | M1 | UI |
| UX-005 | The status bar MUST show, for the connection of the focused tab: the environment tag, the read-only lock, the session cost meter (PRD-016), and a summary of running jobs. | M2 | UI |
| UX-006 | When the app is offline or a connection's credential has failed, a persistent banner in the affected tabs MUST say so and offer the next step. | M1 | UI |
| UX-007 | On desktop the app MUST integrate with the platform: a native title bar or a custom one that keeps native window controls, the macOS menu bar, standard window shortcuts, and, once the store exists (M1), remembered window size and position. From M11 the user chooses between the two (UX-304). At M0 this means, on Windows and macOS, the system's title bar with its window controls and the system's own window keys, and on macOS an application menu titled FireCraft with About, Hide (`Cmd+H`), Hide Others, Show All and Quit (`Cmd+Q`), `Cmd+M` to minimize the window and `Cmd+W` to close it (from M2 `Cmd+W` closes a tab first, UX-140). The app handles those two keys itself, because the toolkit's menu has no Window menu (KC-248). A window minimized with `Cmd+M` MUST work as before once the user brings it back: the toolkit goes on holding such a window to be minimized and would run no interface for it, so the desktop app withdraws that when the window has the keyboard focus again (KC-359). The Edit, View, Window and Help menus arrive with the features they list. The macOS half is also checked on every commit, by driving the packaged app's window, menu bar and keys on the macOS runner (KC-249). | M0 | M, U, UI |

### Home: the list of projects

From M1, Home is where a session starts. It is titled **Projects** and lists the user's saved
connections, so that opening a project is one action from the moment the app is up, and after
them the Google accounts that are signed in, each with its projects that are not added yet. The
connection switcher in the top bar (UX-003) lists the same connections from anywhere else in the
app.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-360 | **Home** MUST be the first screen the app shows when it starts, and MUST list every saved connection in the user's groups and order (CON-061), followed by the signed-in Google accounts (UX-363). Each entry shows the connection's name, its project ID, its environment tag by text, icon and color (SEC-051), its read-only lock, the principal of its credential or that it is an emulator, and its state whenever it is not ready to use: needs attention (CON-053, CON-130), its credential must be supplied again (CON-127), or its emulator is stopped (CON-034). A project that two connections reach is listed once for each, because their credential, tag or lock differ. Showing Home MUST NOT send a request: what it lists comes from the store, and an account's projects are asked for only when the user asks (UX-363). | M1 | UI, E |
| UX-361 | Selecting an entry of Home MUST open that connection, by one click or tap or by Enter on the focused entry. Opening makes it the active connection, which the switcher, the rail and the status bar then show, and puts its overview in the workspace: its name, project, tag, lock and principal, and for each service the last result of the connection test (CON-002) with its time and a way to run the test again. Opening by itself MUST NOT send a request to the project; the test does, when the user runs it. A connection that is not ready opens on the same overview, with the reason and the next step in place of the results. From M2 the overview leads to the screen of each service the test found reachable. | M1 | UI, E |
| UX-362 | Home MUST offer **Add project** as its one primary action. It opens **Add connection** (CON-001) with the methods the platform has. On desktop: a service account key file that is chosen, dropped or pasted (CON-010); signing in with a Google account in the browser (CON-080) or through `gcloud` (CON-020), and picking from the projects that account can reach (CON-024); a pasted token (CON-026); and an emulator. On the web: a key file, a pasted token and an emulator, with Google sign-in said to arrive later (CON-001). A JSON file dropped anywhere on Home MUST start **Add connection** with that file, as a service account key or, on desktop, as an OAuth client, according to what the file is (CON-010, CON-129); any other file is refused with the reason. With no saved connection and no signed-in account Home MUST show its empty state (UX-160) with the same action, and on desktop the sign-ins found on the device (CON-126) and the emulators that discovery found (CON-117). | M1 | UI |
| UX-363 | Home MUST show each signed-in Google account (CON-132) after the connections, under the account's address: the name of its OAuth client, its state when it needs attention (CON-130) or lacks a scope (CON-105), and the actions **Show projects**, **Sign out** (CON-106) and, in those states, **Sign in again** and **Grant access**. **Show projects** lists the account's Firebase projects (CON-024), and FireCraft does the same once, by itself, right after a sign-in. The projects that no connection of the account reaches yet are then listed under the account by display name and project ID, each marked "not added"; a project that such a connection reaches is not repeated there, because its connection is already on Home. Selecting a project that is not added asks only for its environment tag (CON-003), in a dialog that shows the project ID in full, as the project's identity, above its display name; it then saves the connection and opens it (UX-361). Names and addresses that Google supplies are shown cleaned (SEC-128). The list is kept for the session and is not stored: after a restart the account shows **Show projects** again, and nothing is requested until the user chooses it. A test shows that the store holds the same records before and after **Show projects**. While the listing runs the account shows that it does, the listing can be cancelled, and a refused or incomplete listing says so in place of the list, with the offer to type a project ID (CON-102). | M1 | UI, E, C, U |
| UX-364 | Home MUST offer search over name, project ID, tag and account address when it lists more than eight entries, as the switcher does (UX-003); the search also covers the projects listed under an account, and matches the cleaned text that is shown (SEC-128). Each connection MUST offer its own actions that exist at the stage (its settings, CON-060; duplicate, CON-062; remove, CON-109) from a menu that the keyboard and the context menu both reach. The arrow keys move between entries, groups and accounts in the order shown, and Enter opens or selects the focused one. The accessible name of an entry gives the connection's name, project ID, tag, lock and state, and that of a project not yet added says so (UX-120). In the Compact class Home is one column, an account's actions are in a menu, and nothing is reachable by hover alone. | M1 | UI |

### Windows

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-300 | On desktop the user MUST be able to open several native windows (`Mod+Shift+N`), open any item or connection in a new window, and drag a tab from one window to another. All windows run in one process and share the engine, store, connections, jobs and cost meter, so a change made in one window appears at once in every window that shows the same item (KC-185). | M11 | UI, E |
| UX-301 | On restart the app MUST restore every window with its size, position, tabs and splits, under the rule of UX-024 that restored tabs issue no remote request until the user loads them. | M11 | UI, E |
| UX-302 | On the web, "Open in new window" MUST open a new browser tab running a second instance of the app. Under ARC-045 that instance cannot write while another holds the store, and it MUST say so and offer to take over. The web interface MUST present splits (UX-022) as the way to see items side by side, and the platform capability matrix MUST carry this difference. | M11 | W, UI |
| UX-303 | On desktop each window MUST offer always-on-top and fullscreen, from the window menu, the command palette and a bindable shortcut. On the web, fullscreen MUST use the browser's fullscreen mode where the browser allows it, and always-on-top MUST be shown as unavailable with the reason (ARC-022). | M11 | UI, M |
| UX-304 | On desktop the user MUST be able to choose between the native title bar and FireCraft's own title bar, which keeps native window controls in the platform's position (UX-007). With FireCraft's title bar on Windows, `F10` and `Alt` MUST open the app menu from the keyboard. | M11 | UI, M |

## 4. Navigation

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-020 | Opening a resource MUST open it in the current tab, or in a new tab with a modifier (Ctrl or Cmd click, middle click) or from the context menu. | M2 | UI |
| UX-021 | Tabs MUST be reorderable by dragging, closable, duplicable and pinnable, with "close others" and "close to the right". When tabs overflow, they scroll and a menu lists them all. | M2 | UI |
| UX-022 | From the Medium breakpoint up, the workspace MUST support splitting into panes horizontally and vertically, moving tabs between panes by dragging, and resizing panes. | M2 | UI |
| UX-023 | Each tab MUST keep back and forward history of the resources visited in it. | M2 | UI |
| UX-024 | On restart the app MUST restore every window with its open tabs, splits and selections (UX-301). Restored tabs MUST NOT issue remote requests until the user focuses them and chooses to load, so that reopening the app costs nothing. | M2 | UI, E |
| UX-025 | The **command palette** MUST open with one shortcut and list, with fuzzy matching: every command available in the current context with its shortcut, open tabs, connections, known resources of every connection (UX-316), saved queries and settings. Recently used entries rank first. Resources join the list in M2 (UX-316) and saved queries in the milestone that brings them (spec 007). | M1 | U, UI |
| UX-026 | **Go to path** MUST accept a typed or pasted resource path for the active service, with completion from names already known locally, and open it. | M2 | UI |
| UX-027 | Every resource view MUST show its full path as an editable breadcrumb with a copy action. | M2 | UI |
| UX-028 | Context menus MUST offer every action that applies to the item under the pointer or focus, and MUST be openable from the keyboard. Every context-menu action is also in the command palette. | M2 | UI |
| UX-305 | Opening an item that is already open in a tab of the same pane MUST focus that tab instead of opening a second one, unless the user asks for a new tab (UX-020). | M2 | UI |
| UX-306 | Every tab MUST have a type, shown by icon and accessible name: collection or listing, query result, collection-group query, single item (document, user, file, node), and the app's own views (Jobs, Activity, Settings, and later dashboards, scripts and the assistant). Each service specification lists the tab types it adds. | M2 | UI |
| UX-307 | The user MUST be able to rename a tab, and to return it to its automatic title. A custom title is kept when the tab is restored (UX-024). | M2 | UI |
| UX-308 | The user MUST be able to reopen recently closed tabs, most recent first, by shortcut and from a menu that lists at least the last 20 closed in the session. A reopened tab returns with its query, view and scroll position and loads only when the user asks (UX-024). | M2 | UI |
| UX-309 | The user MUST be able to change the connection of a tab in place, for example from Production to the matching emulator, keeping the path and the query. The tab's environment marking changes at once (UX-004), and no request is sent until the user runs or loads. | M2 | UI |
| UX-310 | The user MUST be able to move focus to the next and previous pane, and move the current tab to the next pane, by shortcut and from the tab's context menu. | M2 | UI |
| UX-311 | A tab's toolbar MUST offer **Clear results**, which empties the loaded results and frees their memory while keeping the query and view settings. | M2 | UI |
| UX-312 | **Peek** MUST show any item (document, user, file, node, saved query) in an overlay above the current tab, leaving the tab's query, selection and scroll position unchanged. Peek is read-only and opens from context menus, a shortcut, a modifier-click, the path bar, references, global search and bookmarks; Escape closes it, and it can be promoted to a tab or, on desktop, a window. | M2 | UI |
| UX-313 | The context menu of every item MUST offer Open, Open in new tab, Open in new window (desktop), Peek, Bookmark, Copy path, Copy ID and Copy link, each as soon as its feature exists. | M11 | UI |
| UX-314 | Each segment of the path bar (UX-027) MUST have a context menu with Open, Open in new tab, Peek, Copy path up to this segment and Bookmark. Editing the path inline MUST pre-select the last segment when it is a document ID, and on a collection MUST place the caret after a trailing slash ready for a document ID. | M2 | UI |
| UX-315 | **Find in page** (`Mod+F`) MUST search the visible text of the focused view of any kind (table, tree, JSON, inspector, Storage listing, Realtime Database tree), show the match count, step forward and back, and close with Escape. It MUST say that it searches loaded content only. It extends UX-108. | M2 | UI |
| UX-316 | The command palette (UX-025) MUST group its entries as Recent, Commands, Go to and Utilities, let a typed prefix restrict it to one group, and list the known resources of every connection, each labeled with its connection and environment tag. | M2 | UI |
| UX-317 | The palette's Utilities MUST generate, locally from the `Random` and `Clock` ports: UUID version 4 and version 7, a short random ID, a NanoID, a KSUID, a Firestore-style document ID (FS-080), a Realtime Database push ID and a random number in a chosen range. The result is copied to the clipboard or inserted into the focused field, at the user's choice. | M2 | U, UI |
| UX-318 | Pasting into the command palette or Go to path (UX-026) a Firebase console URL for a Firestore document or collection, an Authentication user, a Cloud Storage object or folder, or a Realtime Database node, or a FireCraft link (UX-333), MUST open the matching item in a connection for that project: the user chooses when several match, and is offered to add a connection when none does. A URL that FireCraft cannot map MUST be reported as such, never guessed (KC-188). | M9 | U, UI |
| UX-319 | A collapsed navigator MUST be revealable for a moment, by resting the pointer at its edge of the window or by shortcut, and MUST hide again when focus leaves it. The tap equivalent of UX-044 applies. | M11 | UI |
| UX-320 | Each connection MUST have a home view that lists its services, bookmarks, saved workspaces, dashboards and recently opened items, and shows the first step for any service that has nothing yet (UX-160). | M11 | UI |

## 5. Responsive layout

Widths are in logical points of the app window or browser viewport, divided by the interface
scale (UX-068). This is the **layout width**: the space the layout really has. A window 1280 points
wide at a scale of 200% has a layout width of 640 points and is laid out as Medium.

| Class | Width | Layout |
| --- | --- | --- |
| **Compact** | below 640 | One region at a time. The rail becomes a bottom bar. Navigator, workspace and inspector are pages with back navigation. Tables show as cards. No splits. |
| **Medium** | 640 to 1023 | Rail and workspace are visible. The navigator and inspector open as overlay drawers. Splits allowed. |
| **Expanded** | 1024 to 1439 | Rail, navigator and workspace are visible. The inspector opens as a side panel that narrows the workspace, or as an overlay. |
| **Wide** | 1440 and above | All regions visible side by side. |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-040 | The layout MUST adapt between the four classes as the window is resized, without restarting, losing state or losing focus. | M0 | UI |
| UX-041 | Every feature MUST remain reachable in every class. A feature may move (for example into a menu or a full-screen page) but MUST NOT disappear. | M0 | UI |
| UX-042 | A screen MUST NOT require horizontal scrolling of the whole window at any layout width from 360 points up. Tables scroll horizontally inside their own area. Below a layout width of 360 points (a narrow window at a large interface scale) the layout MUST stay 360 points wide and the window MUST scroll sideways over it, with every control still reachable by keyboard and by pointer. The app asks its host for a minimum window size of 360 by 320 layout points (320 leaves the narrowest layout its bars and a workspace of several rows, and fits a 1366 by 768 screen at an interface scale of 200%) and states it once: the host applies the interface scale and the display scale, and the app asks again only when a changed scale is in force, at its next frame after a change of display. | M0 | UI |
| UX-043 | In the Compact class a table MUST default to a card list showing the row's identifier and its most relevant fields, with a control to switch to the scrolling table. | M2 | UI |
| UX-044 | With a touch or other coarse pointer, interactive targets MUST be at least 44 by 44 points and hover-only affordances MUST have a tap equivalent. | M0 | UI |
| UX-045 | Dialogs MUST fit the viewport at every class, becoming full-screen sheets in Compact, and MUST keep their primary and cancel actions visible without scrolling. | M0 | UI |
| UX-046 | UI snapshot tests MUST render every screen at 360, 800, 1280 and 1920 points wide in both themes. | M0 | UI |

## 6. Themes and tokens

Screens never contain a literal color, size, spacing or font. They use **tokens**. The contrast
test (UX-064) is the authority for the values below: a value that fails it is corrected here and in
the code together.

The named colors are those of the [brand guidelines](../../brand/README.md): Coal `#101116`, Slate
`#1D2029`, Mist `#B6BDCB`, Snow `#F6F7FA`, Gold `#FFD34D`, Orange `#FF801F` and Coral `#FF5359`, and
on white `#525968` for secondary text, `#964000` for links and `#B51E32` for destructive actions. The
guidelines name no color for the steps between surfaces, for control edges, for muted text or for the
other statuses; those are chosen here. They differ from the guidelines in one value: in the dark theme
Coral does not reach 4.5:1 as text on a hovered or selected row, so error text is a lighter coral, and
Coral itself stays the fill of a destructive button.

### Color tokens

| Token | Role | Dark | Light |
| --- | --- | --- | --- |
| `canvas` | Window background | Coal `#101116` | `#FFFFFF` |
| `surface` | Panels, cards | Slate `#1D2029` | Snow `#F6F7FA` |
| `raised` | Popovers, dialogs | `#262A36` | `#FFFFFF` |
| `field` | Inputs and other things to type in or press | Coal `#101116` | `#FFFFFF` |
| `hover` | Hovered row or control | `#2E3342` | `#E9EBF1` |
| `selected` | Selected row or item | `accent-fill` at 14% over `surface` | `accent-fill` at 30% over `surface` |
| `border` | Dividers, resting control edges | `#363C4C` | `#DADDE6` |
| `border-strong` | Control edges that must reach 3:1 | `#7C8497` | `#737A8B` |
| `text` | Primary text | Snow `#F6F7FA` | Coal `#101116` |
| `text-secondary` | Labels, secondary text | Mist `#B6BDCB` | `#525968` |
| `text-muted` | Hints, placeholders, disabled | `#A0A8B8` | `#5E6575` |
| `accent` | Accent text, icons and links, the focus ring, thin marks of selection | Gold `#FFD34D` | `#964000` |
| `accent-fill` | Fill of the primary button, of a switch that is on and of other filled accent controls | Gold `#FFD34D` | Gold `#FFD34D` |
| `accent-fill-ink` | Text and marks on `accent-fill` | Coal `#101116` | Coal `#101116` |
| `danger` | Error text, icons of errors, destructive menu items | `#FF7B80` | `#B51E32` |
| `danger-fill` | Fill of a destructive button | Coral `#FF5359` | `#B51E32` |
| `danger-ink` | Text on `danger-fill` | Coal `#101116` | `#FFFFFF` |
| `warning` | Warnings | Orange `#FF801F` | `#7A5C00` |
| `success` | Success | `#3FBF7F` | `#1E7F4F` |
| `info` | Neutral information | `#4DA3FF` | `#1C6DD0` |
| `env-production` | Production tag | `danger` | `danger` |
| `env-staging` | Staging tag | `warning` | `warning` |
| `env-development` | Development tag | `info` | `info` |
| `env-local` | Local tag | `success` | `success` |
| `connection.1` to `connection.8` | The optional colour of a connection, shown beside its environment tag (CON-112) | Chosen in M1 so that each passes UX-064 | Chosen in M1 so that each passes UX-064 |
| `shadow` | Shadow of the two elevation levels | black at 43% | black at 18% |
| `backdrop` | Dimming behind a dialog | black at 55% | black at 55% |

The accent has two jobs, which need different colors in the light theme. As text, an icon, a link or
the focus ring it must reach 4.5:1 on every surface, so the light `accent` is the guidelines' link
color, a burnt orange. As the fill of the primary button it is Gold with Coal text in both themes.
Gold does not reach 3:1 against the light surfaces around it, so a filled accent control draws its
edge in `accent`. A view has one gold action.

Some colors are derived from the tokens above, so that they follow any correction: the hover and
pressed fills of filled buttons (a hover mixes 12% of `text` into the fill, a press 12% of black),
and the tinted backgrounds of status chips and banners (the status color at 14% over the surface
beneath). The contrast test covers the derived colors as well, as backgrounds for the text and icons
drawn on them.

Data-type colors (string, number, boolean, null, timestamp, reference, geopoint, bytes, array, map,
vector) are a separate token group used only in data views, always paired with a type icon or label.

Chart series colors are a further categorical group (DSH-064). The accent may be chosen from a set
of accent tokens (UX-345), each of which passes UX-064 in every theme; the environment colors never
follow the accent. The Midnight theme (UX-344) adds its own column of values, set when M11 starts.

### Scale tokens

| Group | Tokens |
| --- | --- |
| Type (points) | `display` 32 and `title` 20 in the title face · `heading` 16 bold · `body` 16 · `button` 14 bold · `small` 14 · `caption` 12 · `mono` 14 · `mono-small` 12 |
| Line height | 1.5 × size for wrapped text; single-line controls center their text |
| Spacing | 2 · 4 · 8 · 12 · 16 · 24 · 32 · 48 |
| Corner radius | 4 (rows, chips) · 8 (controls) · 12 (cards, dialogs) |
| Control height | `compact` 24 · `regular` 32 · `large` 40 |
| Row height | `compact` 24 · `comfortable` 32 |
| Icon size | 14 · 16 · 20 · 24 |
| Motion | 120 ms standard · 200 ms for panels and dialogs · ease-out |
| Focus ring | 2 points in `accent`, offset 2 points, never clipped |
| Elevation | Two levels: popover, dialog |

**Fonts.** Space Grotesk Bold for titles, Inter for interface text and DM Mono for data and code, all
under the SIL Open Font License and embedded in the app. Space Grotesk and DM Mono have no Greek or
Cyrillic, which fall back to Inter. **Icons.** Lucide, under the ISC license, embedded.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-060 | The app MUST offer Light, Dark and System themes. System follows the operating system or browser and changes live when it changes. | M0 | UI |
| UX-061 | Switching theme, density or scale MUST take effect at once, with no restart and no loss of state. | M0 | UI |
| UX-062 | Every color, size, spacing, radius, duration and font in the `ui` crate MUST come from a token. A test MUST scan the `ui` sources outside the token and component modules and fail on a color literal, or on a numeric literal other than 0 and 1 used as a size, spacing, radius or duration. | M0 | U |
| UX-063 | A density setting MUST offer Comfortable and Compact, changing row and control heights consistently everywhere. | M0 | UI |
| UX-064 | A test MUST compute contrast for every color the interface draws as text or as a meaningful graphic against every background it is drawn on, in both themes, and fail below 4.5:1 for text and 3:1 for control edges, icons that carry meaning, and focus rings. Components declare the pairs they draw and take their colors from those declarations; a check MUST fail on a foreground color taken any other way. | M0 | U |
| UX-065 | Fonts and icons MUST be embedded in the build. The app loads none from the network (SEC-071). Their licenses are recorded in `NOTICE` and the third-party license bundle. | M0 | U, R |
| UX-066 | Data MUST be shown exactly as stored. Where the interface cannot render a script or character well, the value MUST still copy, export and round-trip unchanged, and the cell MUST indicate that rendering is approximate. | M2 | U, UI |
| UX-067 | On desktop, text in scripts not covered by the embedded fonts MUST fall back to fonts installed on the system. On the web, additional font coverage is loaded on demand from the app's own origin. | M2 | UI, W |
| UX-068 | The interface scale MUST be adjustable from 80% to 200% by setting and by shortcut, in addition to honoring the operating system's display scale. | M0 | UI |
| UX-344 | The app MUST offer a second dark theme, **Midnight**, with blue-black surfaces, alongside Light, Dark and System; System MUST let the user choose which dark theme it uses. Midnight passes the contrast test of UX-064 and appears in the gallery and snapshots (UX-082, UX-046). | M11 | U, UI |
| UX-345 | The user MUST be able to choose the accent color from a set of accent tokens, each of which passes UX-064 in every theme. The environment colors MUST NOT change with the accent. | M11 | U, UI |
| UX-346 | Data values MUST be shown in the monospace face by default, and the user MUST be able to switch data views to the interface face and to change the data text size within the type scale. | M2 | UI |
| UX-347 | The interface MUST be offered in English, Spanish, Brazilian Portuguese, German, French, Italian, Japanese, Korean, Simplified Chinese and Traditional Chinese. It MUST follow the operating system or browser language by default, change language at once without restart (UX-061), and show English for any string a catalog lacks. A catalog that no fluent speaker has reviewed MUST be labeled as machine-translated in the language chooser. | M11 | UI, R, U |
| UX-348 | A test MUST check every language catalog for missing keys, unused keys and placeholders that differ from English. Text in a script that the embedded fonts do not cover MUST render through UX-067. | M11 | U, W |

## 7. Components

Screens are assembled from this set. A new need is met by extending a component or adding one here
first, not by drawing something ad hoc in a screen.

| Component | Use |
| --- | --- |
| Button: primary, secondary, quiet, danger | One primary per view. Danger for destructive actions. |
| Icon button | An action with an icon, a tooltip and an accessible name |
| Text field, search field, number field | Single-line input with label, hint and inline validation |
| Text area and code field | Multi-line input in the monospace face, with line numbers where useful |
| Select, combo box | One choice from many, with type-to-filter |
| Segmented control | One choice from two to five visible options (for example Table / Tree / JSON) |
| Checkbox, switch, radio group | Standard semantics |
| Chip and tag | Environment, status, type; removable filter chips |
| Tabs | Workspace tabs and in-panel tabs |
| Menu and context menu | Lists of actions with shortcuts shown |
| Tooltip | Names an icon or explains a disabled control; appears on hover and on focus |
| Dialog and sheet | A task that must be finished or cancelled |
| Confirmation | A dialog for risky actions; see UX-104 |
| Toast | A brief report of a finished action, optionally with Undo |
| Banner | A persistent condition of the view: offline, read-only, partial results |
| Progress bar and spinner | Known and unknown progress; neither repaints when off-screen |
| Empty state | What this place is for and the one action to start |
| Error panel | Category, message, next step, expandable detail (ARC-050) |
| Skeleton rows | Placeholder while the first results load |
| Breadcrumb path | UX-027 |
| Splitter | Resizes adjacent regions |
| Card | A bounded group of related content |
| Key-value list | Label and value pairs in the inspector |
| Peek overlay | An item shown read-only above the current tab (UX-312) |
| Chart | Every chart in the app ([spec 015](015-dashboards.md), DSH-060) |
| Dashboard grid | Widgets placed and resized on a grid (DSH-003) |
| Notification list | The notification center's entries (UX-354) |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-080 | Every component MUST define and visibly render its states: rest, hover, pressed, focused, selected, disabled, invalid and busy, as applicable. A field has no pressed state. A selected item is never marked by color alone: it also carries an edge, a weight or a check mark. | M0 | UI |
| UX-081 | Every component MUST name itself, state its role and expose its state and value to the accessibility tree (section 9). | M0 | UI |
| UX-082 | A component gallery MUST render every component in every state, in both themes and both densities. It is the source of the UI snapshot tests and of the screenshots in the documentation. | M0 | UI |
| UX-083 | A disabled control MUST explain why it is disabled, on hover and on focus. | M0 | UI |

## 8. Shared data views

The services share the same views of data, so that a table of documents, users or files behaves the
same way everywhere.

### Table

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-100 | The table MUST render only visible rows and columns and meet ARC-061 with 100,000 rows. | M2 | B |
| UX-101 | Columns MUST be resizable, reorderable, hideable and pinnable, with a column chooser that has search. The identifier column is pinned by default. Column layout is remembered per connection and resource pattern. | M2 | UI |
| UX-102 | The table MUST distinguish a field that is *absent* from one that is *null*, and from an empty string, at a glance and to assistive technology. | M2 | UI |
| UX-103 | Sorting by a column header MUST state whether it sorts only the rows already loaded or re-runs the query on the server, and MUST never silently do the former when more rows exist. | M2 | UI |
| UX-104 | Rows MUST be selectable singly, by range and by toggling, with "select all loaded" and, where the source supports it, "select all that match" as distinct choices that state their counts. | M2 | UI |
| UX-105 | Cells MUST be navigable with the arrow keys, copyable singly or as a block (tab-separated text and JSON), and editable in place where the service allows it. | M2 | UI |
| UX-106 | Nested maps MUST be viewable both collapsed into one cell and expanded into one column per nested field, per column, at the user's choice. | M2 | UI |
| UX-107 | Long values MUST be truncated with an indication and expandable without leaving the table. | M2 | UI |
| UX-108 | **Find in view** MUST search the loaded rows, highlight matches and step through them, and MUST say that it searches loaded rows only. Find in page (UX-315) extends this to every view. | M2 | UI |
| UX-200 | The column chooser MUST let the user add a column for any field path, including a nested path and a field that no loaded row has yet. Rows that lack the field show it as absent (UX-102). | M2 | UI |
| UX-201 | Column widths MUST be set automatically from the content of the rows first shown, within a minimum and a maximum, unless the user chose fixed-width columns in Settings. Dragging a column edge resizes the column, and double-clicking the edge restores the automatic width. | M2 | UI |
| UX-202 | The user MUST be able to sort by several columns, adding a column with a modifier-click on its header; each header shows its direction and its position in the sort, and UX-103 applies to the whole sort. Sorting loaded rows MUST compare numbers by value and all-digit identifiers as numbers, and say that this order can differ from the server's. | M2 | U, UI |
| UX-203 | A service MAY supply metadata columns (for Firestore, FS-203). They MUST be offered in the column chooser and hidden by default, and the user MUST be able to choose which columns, metadata included, a new view of a resource pattern shows by default. | M2 | UI |
| UX-204 | Cells and tree nodes that hold a map or an array MUST be able to show a one-line inline preview of their keys and leading values, truncated per UX-107, switched on or off in Settings and per view. | M2 | UI |
| UX-205 | Each column header MUST have a menu with: sort ascending, sort descending, filter by this column, hide, pin, split or unsplit a map column (UX-106), unsplit all, and the field actions the service allows (FS-218). Filter by this column adds a server condition when the source can run one and otherwise a local filter, and says which it did. | M2 | UI |
| UX-206 | Pasting into a cell or a block of cells MUST parse each value with the editor of its column's current type, show the resulting changes as a diff (UX-114) and apply them only after confirmation, under the same rules as editing in place. | M2 | U, UI |
| UX-207 | Rows and tree nodes MUST be selectable by dragging a rectangle, which Escape cancels. When the result is loaded again (run or refresh), the selection MUST be cleared. | M2 | UI |
| UX-217 | The user MUST be able to copy the values of one or more columns from the selected rows as CSV, JSON or JSON Lines, with an option to keep only unique values. | M2 | U, UI |

### Tree, JSON and value editing

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-110 | The tree view MUST load children lazily, render only visible nodes, show each node's type, and support keyboard expansion and collapse. | M2 | UI, B |
| UX-111 | The JSON view MUST offer syntax coloring, folding, search and copy, and stay responsive for a value of 1 MiB. Larger values are shown with a warning and reduced features rather than freezing. | M2 | UI, B |
| UX-112 | JSON editing MUST validate as the user types, mark the position of an error, and refuse to save invalid input, saying why. | M2 | UI |
| UX-113 | Each data type MUST have a dedicated editor that prevents invalid values and makes the type explicit. Changing a value's type is a deliberate, separate action. | M2 | UI |
| UX-114 | A diff view MUST show two versions of a value or record side by side or inline, marking additions, removals and changes by symbol as well as color. It is used for conflicts, undo previews and bulk-change previews. | M2 | UI |
| UX-208 | The tree MUST offer Expand all and Collapse all on a node; Expand all expands what is loaded and MUST ask before it would issue more than 20 requests. The name column MUST size to its content, be resizable by dragging, keep its width per resource pattern, and return to automatic width on double-click. | M2 | UI |
| UX-209 | Each collapsed record node in the tree MUST show a one-line preview chosen by the user: none, the whole record, chosen fields, or a template (UX-210). The choice MUST be settable app-wide and per resource pattern, from the column header, the toolbar or the context menu, and a per-pattern choice applies to every path that matches the pattern. | M2 | UI |
| UX-210 | A preview template MUST support placeholders for field paths, including nested paths and array indexes, the system fields the service defines, and a format after a pipe for dates and numbers; a doubled brace writes a literal brace. A template that does not parse MUST show its error where it is edited, and its output is inert text (SEC-030). | M2 | U, UI |
| UX-211 | Values in the tree view MUST be editable in place under the same rules as the table (UX-105) and the inspector. | M2 | UI |
| UX-214 | A panel view MUST show a path as adjacent columns, one per level (collection, document, subcollection, fields), each loaded progressively with its own filter and context menu, and MUST let the user switch the focused panel to the table, tree or JSON view. | M2 | UI |
| UX-216 | The JSON editor MUST offer a Format action, a line-wrap toggle, and opening a URL in a string value through SEC-032. | M2 | UI |
| UX-218 | The tree view MUST offer, as an opt-in, selection of items under different parents. Every action offered on such a selection MUST state that it applies to each selected path. | M2 | UI |

### Display options and saved views

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-212 | Display settings MUST offer: timestamp format (ISO 8601, locale or a custom pattern) and time zone; number format (grouping, fixed fraction digits); geopoint format (decimal degrees, or degrees, minutes and seconds); how long identifiers are shortened; quotes around strings; the label for an empty string; grid lines; and whether data uses the monospace or the interface font. These settings MUST change only what is displayed: copy, edit and export use the exact value (UX-066). | M2 | U, UI |
| UX-213 | The user MUST be able to save the state of a data view (view kind; columns with order, width, visibility, pinning and splitting; sort; local filter; preview mode) under a name for a resource pattern, mark one as the pattern's default, and apply, rename or delete saved views. Saved views are kept in the store and hold no data. | M2 | U, UI |

### Maps

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-220 | A map view MUST plot points on an outline map drawn from public-domain geographic data bundled with the app (KC-128) and MUST NOT fetch tiles or any other map data (SEC-031). It supports pan, zoom and selecting a point to select its record, and states how many records could not be plotted and why. | M8 | U, UI, R |

## 9. Accessibility

Targets are the WCAG 2.2 level AA success criteria that apply to a native or canvas-rendered
application.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-120 | Every interactive control and every drawn region that conveys information MUST expose a role, a name that begins with its visible label, its state and its value. A test MUST walk the accessibility tree of every screen and fail on an unnamed or role-less node. | M0 | UI |
| UX-121 | Everything MUST be operable by keyboard in a logical order, with a visible focus indicator and no focus trap. Escape closes the topmost overlay and returns focus to what opened it, and never leaves the focus on nothing: when the focus was outside what Escape closes, or Escape closes nothing, the focus stays on its control. In a code field, where Tab indents, Escape releases the focus so that the next Tab moves on. Closing a drawer or a page in any other way (Back, Close, its toggle or its shortcut) does the same; when the control that opened it is not drawn after the close, the focus goes to the region's toggle. When a change of layout class hides the region or the control that holds the focus, the focus goes to the control that opened that region when it is drawn after the change, otherwise to the region's toggle, and never to nothing. A drawer or a page opened from the keyboard (its shortcut, or Enter or Space on its toggle) or from a menu used from the keyboard takes the focus; a side region beside the workspace leaves the focus on its toggle, and opening with the pointer moves no focus. Under a page that covers the workspace nothing can be reached by keyboard or read by assistive technology, and what was there is kept. A menu returns the focus to its button after keyboard use; after pointer use it leaves no focus ring. A shortcut acts only when its own modifiers are held and no other, among Ctrl or Command, Shift, and Alt or Option (the toolkit reports no Windows key outside macOS), so that a key combination that belongs to the system or the browser (`Ctrl+Shift+I`) is never taken for one of the app's; the zoom shortcuts are the exception, because a keyboard layout may need Shift for the plus sign. A shortcut of the app acts once for each press: while the key is held, its repeats do nothing and reach no other control. The zoom shortcuts repeat, as they do in a browser. | M0 | UI |
| UX-122 | Contrast MUST meet UX-064 in both themes. | M0 | U, UI |
| UX-123 | Color MUST NOT be the only way any information is conveyed: environment, status, data type, validation and differences also use text, icon or shape. | M0 | UI, R |
| UX-124 | Interface scale from 80% to 200% (UX-068) MUST NOT clip or overlap content or remove functionality. | M0 | UI |
| UX-125 | When the operating system or browser asks for reduced motion, transitions MUST be removed or reduced to a fade. No information is conveyed by motion alone. The desktop app reads the setting on Windows and macOS (KC-236) when it starts, off the interface thread, and draws with motion reduced and without a notice until that first reading arrives, for at most five seconds: after that the setting counts as never read, with the notice below, until the reading arrives, and the reading is still taken then. It reads it again while it draws, at most every two seconds, and a reading that fails after one succeeded keeps the last good reading. The web build reads the browser's `prefers-reduced-motion`. Where nothing reports the setting or no reading has ever succeeded (Linux at this stage, a browser without `matchMedia`, or calls that failed), following the system means full motion, Settings says so beside the Motion setting, and the user can choose reduced motion there. | M0 | UI, U |
| UX-126 | Pointer targets MUST be at least 24 by 24 points (44 by 44 on coarse pointers, UX-044). | M0 | UI |
| UX-127 | A change that happens away from the focus (results loaded, a job finished, an error) MUST be announced to assistive technology. | M2 | UI |
| UX-128 | Virtualized tables and trees MUST expose their total size and each visible item's position to assistive technology. | M2 | UI |
| UX-129 | Validation errors MUST be stated in text next to the field and associated with it. A placeholder is never the only label. | M0 | UI |
| UX-130 | The interface MUST NOT time out on the user, except for the security lock. Confirmations wait indefinitely. A toast that offers Undo stays at least ten seconds and the action remains available in the activity log afterwards. | M2 | UI |
| UX-131 | Before each minor release, a written screen-reader script covering the main journeys MUST be run on Windows and macOS and its result recorded. | M13 | M |
| UX-132 | The web build exposes no accessibility tree to browser assistive technology (KC-086). Its start screen MUST say so and point to the desktop app, until a toolkit version that exposes one is adopted. The web build MAY offer the toolkit's spoken description of the focused control as an experimental setting, off by default. | M0 | W, UI |
| UX-133 | An increased-contrast variant of each theme SHOULD be offered and SHOULD follow the operating system's contrast preference. | M13 | UI |

## 10. Keyboard

`Mod` is Ctrl on Windows, Linux and the web, Cmd on macOS. Browsers reserve some combinations; the
web build uses the alternatives shown. The web column is checked in each tier-1 browser on each
platform before M2 (KC-205): a combination that a browser keeps for itself is replaced or left
without a default, and every action stays reachable from a menu or the command palette.

| Action | Desktop | Web |
| --- | --- | --- |
| Command palette | `Mod+K` | `Mod+K` |
| Go to path | `Mod+P` | `Mod+P` |
| New tab | `Mod+T` | `Alt+T` |
| Close tab | `Mod+W` | `Alt+W` |
| Next / previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` | `Alt+]` / `Alt+[` |
| Go to tab 1…8 | `Mod+1`…`Mod+8` | `Alt+1`…`Alt+8` |
| Go to last tab | `Mod+9` | `Alt+9` |
| Reopen closed tab | `Mod+Shift+T` | no default; tab menu and palette |
| Focus next / previous pane | `Mod+Alt+]` / `Mod+Alt+[` | same |
| Move tab to next pane | `Mod+Alt+Shift+]` | same |
| New window | `Mod+Shift+N` | not offered (UX-302) |
| Split pane | `Mod+\` | `Mod+\` |
| Toggle navigator / inspector | `Mod+B` / `Mod+I` | `Mod+B` / `Mod+I` |
| Run | `Mod+Enter` | `Mod+Enter` |
| Refresh the view | `Mod+R` | `Alt+R` |
| Find in view | `Mod+F` | `Mod+F` |
| New item | `Mod+N` | `Alt+N` |
| Edit / commit / cancel | `Enter` or `F2` / `Mod+S` or `Enter` / `Esc` | same |
| Delete selection (asks first) | `Delete` | `Delete` |
| Copy / copy as JSON | `Mod+C` / `Mod+Shift+C` | `Mod+C` / `Alt+Shift+C` |
| Zoom in / out / reset | `Mod+=` / `Mod+-` / `Mod+0` | same |
| Settings | `Mod+,` | `Mod+,` |
| Keyboard shortcut reference | `F1` | `F1` |
| User guide | `Shift+F1` | `Shift+F1` |
| Peek the selected item | `Shift+Space` | `Shift+Space` |
| Global search | `Mod+Shift+F` | `Mod+Shift+F` |
| Bookmark the current item | `Mod+D` | `Alt+Shift+D` |
| Bookmarks | `Mod+Shift+O` | `Alt+Shift+O` |
| Reload all | `Mod+Shift+R` | `Alt+Shift+R` |
| Fullscreen | `F11` (Windows, Linux), `Ctrl+Cmd+F` (macOS) | the browser's own |
| Assistant / assistant request log | `Mod+J` / `Mod+Shift+J` | `Alt+J` / `Alt+Shift+J` |
| Quit | `Cmd+Q` (macOS), `Alt+F4` (Windows), `Ctrl+Q` (Linux) | not applicable |

Always-on-top, saving a workspace and the notification center have no default shortcut and can be
bound (UX-350).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-140 | The shortcuts above MUST work as listed. Each is shown next to its action in menus and the command palette. | M2 | UI |
| UX-141 | A shortcut MUST NOT trigger a destructive action without the confirmation that the same action needs when invoked by pointer. | M2 | UI |
| UX-142 | The shortcut reference MUST list every shortcut for the current platform and be searchable. | M2 | UI |
| UX-143 | The user MUST be able to change shortcuts, with conflicts detected (UX-350). | M11 | UI |
| UX-349 | The shortcut table of this section also lists shortcuts of features that arrive in later stages; each MUST work from the milestone of the feature it invokes. | M11 | UI |
| UX-350 | The user MUST be able to assign one or more shortcuts to any command and interface action, including a command with fixed parameters (for example "switch to connection *shop-prod*" or "open bookmark *Unpaid orders*"), remove a default, and reset one or all. A conflict with another binding or, on the web, with a combination the browser reserves MUST be shown before it is saved. It details UX-143. | M11 | U, UI |
| UX-351 | Custom shortcuts MUST be part of the settings export and import (LOC-040). | M11 | U |
| UX-352 | **Reload all** MUST refresh every loaded view in the current window, re-establish live updates and re-check each connection's credential, and say what it reloaded. | M11 | UI |

## 11. Feedback, settings and first run

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-160 | Every view MUST have designed loading, empty, partial and error states. An empty state says what belongs there and offers the action to begin. | M0 | UI |
| UX-161 | A result that is incomplete (a page of a larger set, a limit reached, a partial failure) MUST say so where the result is shown, with the numbers. | M2 | UI |
| UX-162 | A confirmation for a risky action MUST state the action, the target connection and its environment tag, and the number of items affected. Its confirm button names the action ("Delete 12 documents"), never "OK". The safe choice has initial focus. | M2 | UI |
| UX-163 | After a change to remote data, a toast MUST report what changed and offer Undo when the change is undoable. | M2 | UI |
| UX-164 | Settings MUST be one searchable screen with sections for Appearance, Behavior, Safety, Privacy, Data and About, and MUST show for each setting its default and a reset. A section that has no setting yet says so in a sentence and shows no placeholder control. About is the last section and is also reachable from the app menu. The search matches a setting's name, description, default and section and the names of its choices, whatever the case. | M0 | UI |
| UX-165 | First run MUST: follow the system theme; show the privacy statement (SEC-093) with the optional release check off; and lead to adding a first connection, with the emulator presented as the risk-free way to try the app. It ends on Home, whose empty state offers this (UX-362). That first run was left is kept as a device-local setting: it is neither exported nor imported, a reset of the settings keeps it, and erasing all data clears it (SEC-092). | M1 | UI, U |
| UX-166 | The About screen MUST show version, build hash, licenses of FireCraft and of every bundled third-party component, and the trademark notice (PRD-041). The build hash is the commit recorded when the app was compiled; a build without one is shown as a development build. The Rust libraries are listed by name, version and license from a list that the build generates from what cargo resolves for each shipped app on every target it is built for, and that the gate refuses when it is stale (`cargo xtask licenses`). The list holds a procedural macro, whose output is compiled into the app, but not a library that only a procedural macro or a build script uses, and not a library that only tests use. The full license texts come with every release as the third-party license bundle (spec 013 section 4), and About names that file after the list: installed with the desktop app, and among each release's downloads for the web app. The list lays out only the rows in view and the current row; it is one stop in the keyboard order, where Up, Down, Page Up, Page Down, Home and End move the current row and scroll it into view, and it is exposed to assistive technology as a list whose current row is its focused item and whose items carry their bounds, their position and the size of the set. About says that the list covers the libraries compiled into FireCraft's apps across all platforms, and that each app's license file holds the texts for what that app contains. When reading the version failed or was cancelled, opening the view again reads it again. | M0 | UI, U |
| UX-353 | The user MUST be able to set where toasts appear (any corner), how long they stay (within UX-130's minimum for toasts that offer Undo), and whether toasts for successful actions appear at all. Errors and warnings always appear. | M2 | UI |
| UX-354 | A **notification center** in the top bar MUST list this session's toasts, job outcomes, errors and warnings with their time, show an unread count, and open each entry's source (job, activity entry, view). It is kept in memory and cleared on exit. | M3 | UI |
| UX-355 | After an update, the app MUST show once the release notes of the new version, bundled in the build, and Help MUST show them at any time. Nothing is fetched (PRD-004). | M13 | UI, U |
| UX-356 | The app MUST offer one-time hints for the command palette, peek, environment tags, the safety policy and the cost meter. Each hint is dismissible, never blocks work, and hints can be turned off and reset in Settings. | M13 | UI |
| UX-357 | Help MUST list every feature area with a one-line description, its shortcut and a link to its page in the bundled user guide (PRD-021). | M13 | UI |
| UX-358 | **Help → Report a problem** MUST copy the diagnostics bundle (ARC-082) and, after confirmation, open the project's public issue tracker in the system browser. The app itself sends nothing. | M13 | UI, R |

## 12. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| UQ-1 | Answered 2026-12-19: `eframe` 0.38 exposes no accessibility tree in the browser (KC-086), so UX-132 applies. Checked again at every toolkit upgrade. | M0 |
| UQ-2 | How well does the toolkit shape complex scripts and right-to-left text (KC-087)? This bounds UX-066. | M2 |
| UQ-3 | Final palette values after the contrast test and a review on real displays. | M0 |
| UQ-4 | Can `eframe` open several native windows that share state, with always-on-top, fullscreen and a custom title bar (KC-185)? This decides UX-300 to UX-304. | M11 |
| UQ-5 | How does a link or a file opened by the operating system reach the running app (KC-186)? This decides UX-335 and UX-342. | M9 |
| UQ-6 | Who reviews each language catalog (OA-12)? Until a fluent speaker has, the catalog is labeled machine-translated (UX-347). | M11 |
| UQ-7 | Answered 2026-12-19. A requested language tag is matched in this order: the exact tag; the tag with subtags removed from the end one at a time; for a Chinese tag that names no script, the script its region implies (`TW`, `HK` and `MO` give Traditional; `CN`, `SG`, `MY` and no region give Simplified); the bare language; the only catalog of that language, or the one marked as its default; English. | M11 |

## 13. Global search

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-321 | **Global search** MUST search, with one query, these sources: collection names (root collections read with `listCollectionIds`, and deeper names known locally); document IDs in root collections, exactly or by prefix (KC-189); Authentication users by exact user ID, email or phone number (KC-052); Cloud Storage object paths by prefix or glob (KC-070); Realtime Database keys by prefix at a chosen path (KC-190); and saved queries marked as search sources (UX-325). | M11 | C, UI |
| UX-322 | The user MUST choose the scope (all connections, the current connection, or chosen connections) and the sources. Before searching, FireCraft MUST show the number of requests and the estimated reads each source will issue; the requests are counted by the cost meter (PRD-016), results stream in per source (ARC-036), and the search is cancellable (ARC-037). | M11 | U, UI |
| UX-323 | Each source MUST state how it matches (exact, prefix, glob, or local names only) and what it cannot search, for example "users by part of a name" or "subcollection names under documents not yet visited". | M11 | UI |
| UX-324 | A result MUST open in the current tab, a new tab, a new window or a peek, and a collection name MUST also open as a collection-group query over every collection with that ID. | M11 | UI |
| UX-325 | A saved query MAY be marked as a search source with one text parameter (FS-057); global search then fills that parameter with the search text and runs the query in each connection of the scope. | M11 | U, UI |
| UX-326 | When nothing in the command palette matches the typed text, the palette MUST offer to run it as a global search. | M11 | UI |

## 14. Bookmarks and saved workspaces

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-327 | The user MUST be able to bookmark any item: database, collection, collection group, document, saved query, user, bucket, folder, file, Realtime Database node, index, dashboard and saved workspace. A bookmark stores the connection, the path and a display name, and no remote data. | M11 | U, UI |
| UX-328 | Bookmarks MUST appear in the navigator, on the connection's home view (UX-320), in the command palette and global search, and in a dashboard widget (DSH-031). They MUST be renamable, reorderable and groupable, and each MAY carry an icon and a color drawn from tokens. | M11 | UI |
| UX-329 | Opening a bookmark whose connection is missing or whose item no longer exists MUST say which, and offer to remove or re-target the bookmark. | M11 | UI |
| UX-330 | The user MUST be able to save the tabs, splits and connections of the current window as a named **saved workspace** with an icon and a color, update it, rename it, delete it, and open it in the current window (after asking, when tabs are open) or in a new window. A saved workspace MAY be marked local-only, which keeps it out of settings sync (LOC-052). | M11 | UI |
| UX-331 | Opening a saved workspace MUST NOT issue a remote request until the user focuses and loads each tab (UX-024). | M11 | E |
| UX-332 | A saved workspace MAY be tied to one connection, and is then listed on that connection's home view. A workspace whose connection is missing MUST open with those tabs marked as needing a connection, with the action to add it (LOC-041). | M11 | UI |

## 15. Links and shareable files

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-333 | The user MUST be able to copy a link to any item, query, saved job, dashboard or saved workspace, both as a `firecraft://` link and as a link to the web app's origin (UX-336). A link names the project ID, the database, instance or bucket, the path, and for a query its definition. It MUST NOT contain a credential, a token, a local connection ID or remote data other than the literal values of a query. | M9 | U |
| UX-334 | Copying a link or a file that contains literal query values MUST state that they may include personal data. | M9 | UI |
| UX-335 | The desktop installers MUST register the `firecraft://` scheme for the current user on Windows and macOS, and the portable build MUST offer to register it. A link opened while the app runs MUST go to the running instance (ARC-045) and open there (REL-059, REL-060, KC-183, KC-186). | M9 | E, M |
| UX-336 | The web app MUST open links of the form `https://<origin>/#open=<link>`, where the part after `#` never reaches the server (KC-187). The web app MUST NOT try to register `firecraft://`, and the platform capability matrix states why. | M9 | W |
| UX-337 | Opening a link MUST only navigate: it opens the target in a tab, with its connection and environment tag, in the not-loaded state of UX-024. It MUST NOT write, run a job, a script or a query, or change a setting. | M9 | U, E |
| UX-338 | A link MUST resolve to a connection by project ID and database, instance or bucket. When several connections match, the user chooses; when none does, FireCraft offers to add a connection for that project, with the credential supplied by the user. Links are untrusted input and are parsed with the bounds of SEC-061. | M9 | U, P |
| UX-339 | The user MUST be able to copy the Firebase console URL of any item that the console can show, and open it in the system browser. | M9 | U, UI |
| UX-340 | A **FireCraft file** (extension `.firecraft`) MUST be able to carry any selection of saved queries, saved jobs, dashboards, saved workspaces and bookmarks. It extends the settings file of LOC-045 with an optional `manifest` member that lists each item with its SHA-256 digest; a file with a manifest is a FireCraft file, and there is one format, not two. A reader MUST verify every digest before applying anything and refuse a file that fails. The interface states that the digest detects damage, not who made the file. | M9 | U, P |
| UX-341 | A FireCraft file MUST NOT contain credentials, tokens, model API keys, query results or undo snapshots. The writer MUST check its output and refuse to write a file that would. | M9 | U |
| UX-342 | A FireCraft file MUST open by file dialog, by dropping it on a window, and on desktop by double-clicking it (the installers and Linux packages register the extension: REL-059, REL-060). Before applying, FireCraft shows the items and lets the user choose them and settle conflicts as in LOC-045. Items for projects with no connection are kept and marked. | M9 | UI, E |
| UX-343 | The user MUST be able to copy a query as JSON (FS-050) and paste query JSON into the query builder of any tab of the same service, by menu and by shortcut. Pasted JSON is validated before it replaces the current query. | M2 | U, UI |

## 16. Commands

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-359 | The commands below MUST be registered (ARC-030). Copying a link to the clipboard, peek, find in page and the notification center are interface-only (ARC-034). | M2 | U |

| Command | Effect | Runs as | Confirm | Requirement | Milestone |
| --- | --- | --- | --- | --- | --- |
| `utilities.ids.generate` | local | call | none | UX-317 | M2 |
| `data_views.list` / `data_views.save` | local | call | none | UX-213 | M2 |
| `data_views.delete` | local | call | required | UX-213 | M2 |
| `search.global` | read | call | none | UX-321 to UX-325 | M11 |
| `bookmarks.list` / `bookmarks.save` | local | call | none | UX-327, UX-328 | M11 |
| `bookmarks.delete` | local | call | required | UX-327 | M11 |
| `workspaces.list` / `workspaces.save` / `workspaces.open` | local | call | none | UX-330 to UX-332 | M11 |
| `workspaces.delete` | local | call | required | UX-330 | M11 |
| `links.resolve` | local | call | none | UX-338; used by the CLI's `open` and the browser companion | M9 |
| `bundles.export` | local | call | none | UX-340, UX-341 | M9 |
| `bundles.import` | local | call | none | UX-342; shows what it will change first | M9 |
