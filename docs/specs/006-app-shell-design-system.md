# 006 · App shell and design system

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-21 |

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
│ ▤ ▲ Shop ▾ / Shop, live ▾ / (default)   PRODUCTION · Read-only      Search   ◷  ⚙ │  Top bar
├──────────────────────┬──────────────────────────────────────────┬──────────────────┤
│ Filter…              │ orders ×  users ×  +                     │ Details          │
│ DEMO-PROJECT         ├──────────────────────────────────────────┤ id    8Hq…       │
│ Overview             │ orders  status == "paid"          [Run]  │ status  paid     │
│ FIRESTORE            │ id        status   total   created       │ total   42.50    │
│ ▾ orders             │ 8Hq…      paid     42.50   2026-12-18…   │ …                │
│ ▸ users              │ 9Kz…      paid     18.00   2026-12-18…   │                  │
│ SAVED QUERIES        │ …                                        │                  │
│ ★ Unpaid this week   │ 50 of ~1,240 · Load more                 │                  │
├──────────────────────┴──────────────────────────────────────────┴──────────────────┤
│ ● Online · Shop, live · Production · read-only   reads 1,290      1 job running    │  Status bar
└────────────────────────────────────────────────────────────────────────────────────┘
 Navigator               Workspace (tabs and splits)                Inspector
```

| Region | Holds |
| --- | --- |
| **Top bar** | The path of the open connection (its group, its name, the database) with its environment tag and whether it is read-only, tinted by the environment; command field and global search, job indicator, notification center, activity log, settings, app menu |
| **Navigator** | The side bar: a filter and one tree of the open connection, with its overview, its services and what they hold, its saved items, Jobs and Activity. Home has none |
| **Workspace** | Tabs, optionally split into panes. Each tab is one view of one resource of one connection |
| **Inspector** | Details of the current selection |
| **Status bar** | Environment, read-only lock, session cost meter, network state, and from M3 a job summary (UX-005) |

Each region shows only what exists at a stage, and never a control that does nothing. The top
bar always holds the app menu and the way to Home, which is the start screen; while a connection is
open it also holds the button that shows or hides the navigator. From M1 Home lists the user's
projects (UX-360).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-001 | The shell MUST consist of the regions above. Service screens place their content in the navigator, workspace and inspector; they do not create window chrome of their own. | M0 | UI |
| UX-002 | The navigator and inspector MUST be resizable by dragging, collapsible by shortcut and by button, and MUST remember their size and state per breakpoint class: for the session in M0, and across restarts once the store exists (M1). | M0 | UI |
| UX-003 | The connection's name in the path MUST open the connection switcher, which MUST list all connections in the user's groups and order (CON-061), show each one's environment tag and lock state, and offer search when there are more than eight. | M1 | UI |
| UX-004 | Every tab MUST show which connection it belongs to and that connection's environment tag (stripe, icon and tooltip). Tabs of different connections can sit side by side. | M1 | UI |
| UX-005 | The status bar MUST show, for the connection and database of the focused tab: the environment tag by text, icon and color (SEC-051); the read-only lock of the connection or of the database (SEC-050, SEC-110); on an emulator connection, that Security Rules are not applied to this access (FS-172); the session cost meter (PRD-016), labeled as emulator requests on an emulator connection (FS-144), unless the user hid it (PRD-055); and the network state (UX-006). From M3 it also shows a summary of running jobs (JOB-001); before M3 it shows no place for one. When the focused view belongs to no connection (Home, Settings), it says "No connection" and shows only the network state. The connection's state is said by a dot and in words, and **Test connection** is a button of the bar. In the Compact class it shows the environment tag, the lock and the network state, and a button named **Status** lists the other items. Each item has an accessible name that begins with its visible text (UX-120). | M2 | UI |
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
| UX-361 | Selecting an entry of Home MUST open that connection, by one click or tap or by Enter on the focused entry. Opening makes it the active connection, which the path, the navigator and the status bar then show, and puts its overview in the workspace: its name, project, tag, lock and principal, and for each service the last result of the connection test (CON-002) with its time and a way to run the test again. Opening by itself MUST NOT send a request to the project; the test does, when the user runs it. A connection that is not ready opens on the same overview, with the reason and the next step in place of the results. From M2 the overview leads to the screen of each service the test found reachable. | M1 | UI, E |
| UX-362 | Home MUST offer **Add project** as its one primary action. It opens **Add connection** (CON-001) with the methods the platform has. On desktop: a service account key file that is chosen, dropped or pasted (CON-010); signing in with a Google account in the browser (CON-080) or through `gcloud` (CON-020), and picking from the projects that account can reach (CON-024); a pasted token (CON-026); and an emulator. On the web: a key file, a pasted token and an emulator, with Google sign-in said to arrive later (CON-001). A JSON file dropped anywhere on Home MUST start **Add connection** with that file, as a service account key or, on desktop, as an OAuth client, according to what the file is (CON-010, CON-129); any other file is refused with the reason. With no saved connection and no signed-in account Home MUST show its empty state (UX-160) with the same action, and on desktop the sign-ins found on the device (CON-126) and the emulators that discovery found (CON-117). | M1 | UI |
| UX-363 | Home MUST show each signed-in Google account (CON-132) after the connections, under the account's address: the name of its OAuth client, its state when it needs attention (CON-130) or lacks a scope (CON-105), and the actions **Show projects**, **Sign out** (CON-106) and, in those states, **Sign in again** and **Grant access**. **Show projects** lists the account's Firebase projects (CON-024), and FireCraft does the same once, by itself, right after a sign-in. The projects that no connection of the account reaches yet are then listed under the account by display name and project ID, each marked "not added"; a project that such a connection reaches is not repeated there, because its connection is already on Home. Selecting a project that is not added asks only for its environment tag (CON-003), in a dialog that shows the project ID in full, as the project's identity, above its display name; it then saves the connection and opens it (UX-361). Names and addresses that Google supplies are shown cleaned (SEC-128). The list is kept for the session and is not stored: after a restart the account shows **Show projects** again, and nothing is requested until the user chooses it. A test shows that the store holds the same records before and after **Show projects**. While the listing runs the account shows that it does, the listing can be cancelled, and a refused or incomplete listing says so in place of the list, with the offer to type a project ID (CON-102). | M1 | UI, E, C, U |
| UX-364 | Home MUST offer search over name, project ID, tag and account address whenever it lists an entry; the search also covers the projects listed under an account, and matches the cleaned text that is shown (SEC-128). Each connection MUST offer its own actions that exist at the stage (its settings, CON-060; duplicate, CON-062; remove, CON-109) from a menu that the keyboard and the context menu both reach. The arrow keys move between entries, groups and accounts in the order shown, and Enter opens or selects the focused one. The accessible name of an entry gives the connection's name, project ID, tag, lock and state, and that of a project not yet added says so (UX-120). In the Compact class Home is one column, an account's actions are in a menu, and nothing is reachable by hover alone. | M1 | UI |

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
| UX-020 | Opening a resource MUST open it in the focused tab when that tab already shows a resource of the same connection, and otherwise in a new tab after the focused one. A connection's overview (UX-361) and a tab of type Query result (FS-300) are never replaced, and Home, Settings and the Activity view are places of the shell, not tabs (UX-306). A new tab is opened instead by a click with `Mod` held (Ctrl, or Cmd on macOS), a middle click, **Open in new tab** in the item's context menu, and on a coarse pointer by a long press that opens that menu. UX-305 applies first. **New tab** (`Mod+T`) opens, after the focused tab, a tab of type Database (FS-300) for the focused tab's connection and database, not loaded (UX-024), with Go to path (UX-026) open in it and its suggestions taken from known names; the tab sends no request until the user opens a path or chooses **Load**. When the focused tab names no database (a connection's overview, UX-361), the tab is opened for that connection once the user has chosen a database in the database picker (CON-114), which opens first and reads its list as FS-001 says; closing the picker opens no tab. When no tab is focused, the active connection (UX-361) is used as from its overview. With no connection open it opens no tab and shows the connection switcher. Replacing the resource of a tab that holds an unsaved edit asks first (UX-365). Following a reference is the plain activation of the reference's own control (FS-089); peek has gestures of its own (UX-312). | M2 | U, UI |
| UX-021 | Tabs MUST be reorderable by dragging and by **Move left** and **Move right** in the tab's context menu, and closable, duplicable and pinnable from that menu. A pinned tab stays before the unpinned tabs of its pane, shows a pin mark and "pinned" in its accessible description, and has no close button: it closes by **Close** in its menu or by the close shortcut. **Close others** closes every unpinned tab of the pane but this one, and **Close to the right** every unpinned tab after it. A duplicate opens just after the original with the same connection, database, path, query, local filter and view, not loaded (UX-024). Closing a tab that holds an unsaved edit asks first (UX-365). When the tabs do not fit, the tab bar scrolls sideways and a button named **All tabs** lists every tab of the pane in order with its connection and environment tag; choosing one focuses it. Each tab is exposed as a tab of a tab list and each close button is named after its tab, as UX-004 does in M1; FireCraft draws the tab bar itself, so the gaps that KC-081 records in a layout library do not apply to it. | M2 | U, UI |
| UX-022 | From the Medium class up, the user MUST be able to split the focused pane to the right or below, from the tab's context menu and the command palette, and to the right by `Mod+\`, up to four panes in the window; a further split is disabled with its reason (UX-083). Tabs move between panes by dragging and by UX-310. Panes are resized by the Splitter component of section 7: by dragging, or with the splitter focused by the arrow keys in steps of 8 points, 64 with Shift, and by Home and End to its limits. No pane is made narrower than 240 points or lower than 160, so a split that would leave one smaller is disabled with its reason (UX-083): the four panes fit only where the window is large enough for them. Each splitter is named after the panes it divides and exposes its position as a value (UX-120). A pane left without tabs closes and its space goes to its neighbor. When the layout class becomes Compact, or the window is made smaller than the smallest sizes of its panes together, the panes are shown one at a time in one tab bar that lists the focused pane's tabs first, the focused tab selected and in view, and the split comes back when the window is large enough again (UX-040). The bars, the shortcuts and the palette act on the tab of the focused pane, which is marked by a line in the accent color and in its accessible description; the keyboard focus or a press of the pointer coming into a pane focuses it. While several panes are shown, each names the environment tag of its tab beside the path (UX-004). When several show the same document, an edit of it is typed in one of them, and the others show the document as it was read, say so and lead there (UX-365). | M2 | U, UI |
| UX-023 | Each tab MUST keep, for the session, a back and forward history of the resources visited in it, up to 50 entries; a visit after going back drops the entries ahead of it. **Back** and **Forward**, buttons of the tab's toolbar that are disabled at either end, and the shortcuts of section 10 return to the resource with its query, local filter and view, not loaded (UX-024): the results seen before are not kept. The entries of a connection that was removed leave the history of every tab, with what was kept for them (CON-136). Leaving a resource that holds an unsaved edit asks first (UX-365). The history is not restored after a restart. | M2 | U, UI |
| UX-024 | On restart the app MUST restore its window's open tabs, with their order, panes and splits, pins and custom titles (UX-307), and each tab's connection, database, path, type, query and view settings. Restored tabs MUST NOT send a remote request until the user focuses one and chooses **Load**, so that reopening the app costs nothing: a restored tab says "Not loaded" and what **Load** will request (for a collection, its first page: up to the tab's page size in reads, FS-009). A tab whose credential must be supplied again (CON-127), or whose database the connection no longer lists (CON-111), is restored with that state and its next step (UX-006); a tab whose connection was removed is not restored, since removing the connection deletes it from the session (CON-136). A tab whose connection is saved and cannot be read (LOC-015) is restored in its place, says so there, and is saved again unchanged. Selections, scroll positions, results and back and forward history are not restored. The session is kept in the `workspace_session` family (spec 004) as one record that holds the panes, as a tree of splits with their direction and ratio, and in each pane its tabs in order, each with the connection's ID, the database ID, the service, the tab type (UX-306), the path, its page size when it has one of its own (FS-009), the query as the sequence number of its entry in `query_history` (LOC-063, LOC-072), the view state that a saved view holds (UX-213) without a local filter's values, the name of the saved view applied if any, the custom title and whether it is pinned; and which tab is focused. It is written with `workspace_session.save` when the tabs change, at most once a second, and on desktop when the app quits, and is not part of a settings export; a quit waits at most two seconds for a query that just ran to say which entry of the history it became (FS-055), and saves the tab without its query when it does not; a save that is refused is sent again after the next pauses, three times in all, and then with the next change; on the web nothing is written once the page is being left (LOC-069), so the session restored there is the one last saved. A tab whose query was never run, or not since the whole collection was, or whose history entry was cleared or has expired, is restored without its query and says so; one whose query was edited after its last run, or whose last query was refused or waits for an answer before it ran (PRD-015), is restored with the query as last run and says so. A calculation of counts, sums or averages is a run too (FS-055): its query comes back with what it calculates, which **Load** does not send. While the rows of a query are shown, the run that brought them is the one that comes back, whatever was calculated since. Counts, sums and averages that were written and not calculated are not kept, and the tab says so. What there is to say of a query is said at every start until the tab is loaded. An entry that the history does not give because of a passing error is not taken for one that is gone: it is asked for again after the next pauses, three times in all; then the tab says so with the code, offers **Try again** beside **Load**, and goes on naming its query until it is loaded without it. An entry is of the connection and database that it ran on: a tab that is moved to another one (UX-309) before its query was read names that entry no more, and says that the query was left behind. While the saved session is being cleared, alone or with everything (LOC-042, SEC-092), no session is saved, and the clearing waits for a save that is under way. A record that cannot be read is set aside as LOC-015 says; the app starts without tabs, says why (`workspace_session.unreadable`), and saves no session until the user deletes that record under **Settings → Data**. A record counts as one that cannot be read when it holds a workspace no build writes: more than four panes (UX-022), a split with fewer than two parts, a tree of splits deeper than four panes can make, or a tab named twice; the depth is checked before the tree is walked. So does one beyond the bounds of the record: 500 tabs; for each tab 8,192 bytes for each of its connection, database, type, path and name of the saved view, 65,536 bytes for its view state, and for a path in Firestore the depth that FS-007 allows. A tab beyond them can be opened and is not saved. What an older build, a removed connection or rounding explains is repaired instead: a ratio that is not a number or outside its range takes the default, a pane without tabs is removed, a focus that names no tab moves to the first tab of its pane, and a custom title is cut and trimmed as renaming does (UX-307). On the web the session is restored once the store is unlocked (SEC-078). A tab whose type this version does not know is kept as it was saved, says so in its place, and is saved again unchanged; what a later version added to the view state of a known type is saved again too. The columns saved with a tab apply when no layout is remembered for its resource pattern; one that is remembered goes first (UX-101). A part of the view state that cannot be read is left out, and the rest of the tab is restored; a page size outside the range of FS-009 counts as none, and a layout for which the record has no room is not saved with the tab. A record that the store does not give because of a passing error is asked for again after the next pauses, three times in all; then the app says so and offers **Try again**, asks again when the open tabs change, and saves no session until the record was read. When the user opened a tab before the record was read, those tabs stay and the record is not restored; one that cannot be read is said to be so then too, and is not saved over. Once the user has cleared the session (LOC-042), a workspace without tabs is not saved again. In M2 there is one window; from M11 every window is restored (UX-301). | M2 | U, UI, E |
| UX-025 | The **command palette** MUST open with one shortcut and list, with fuzzy matching: every command available in the current context with its shortcut, open tabs, connections, known resources of every connection (UX-316), saved queries and settings. Recently used entries rank first. Resources join the list in M2 (UX-316) and saved queries in the milestone that brings them (spec 007). | M1 | U, UI |
| UX-026 | **Go to path** (`Mod+P`, and the Go to group of the palette, UX-316) MUST accept a typed or pasted path of the focused tab's service and database, or one that begins with a database ID of the focused tab's connection (FS-002), read as FS-007 says, which offers both readings as two suggestions when that ID is also a root collection of the focused database; complete the segment being typed from `known_names`, read with `known_names.list` and without a remote request, showing at most 20 suggestions; and open the path as UX-020 says. A path that is not valid by the rules of KC-517 (FS-007) is refused under the field with the rule it breaks (`navigation.path_invalid`) and nothing is opened; a valid document path with no document opens as FS-007 says; a collection with no documents opens empty (UX-160). When the focused view has no connection, Go to path first asks for one. | M2 | UI |
| UX-027 | Every resource view MUST show its full path as an editable breadcrumb with a copy action. A path of more parts than the bar has room for shows the database and the nearest ones, and lists those between them in a menu, each by its own ID with the whole path as its accessible name; in a window or pane of the Compact class it shows the one above alone, and the menu lists the database too. | M2 | UI |
| UX-028 | Context menus MUST offer every action that applies to the item under the pointer or focus and exists at the stage, and MUST open by the secondary click, by a long press on a coarse pointer, and by `Shift+F10` or the Menu key on the focused item; closing a menu returns the focus as UX-121 says. Every context-menu action is also in the command palette. The actions of each kind of item are listed by its service specification (for Firestore, spec 007); those of tabs, panes, path segments and column headers are given by UX-021, UX-022, UX-314 and UX-205. | M2 | UI |
| UX-305 | Opening an item that is already open in a tab of the same pane MUST focus that tab instead of opening a second one, unless the user asks for a new tab (UX-020). | M2 | U, UI |
| UX-306 | Every tab MUST have a type, shown by an icon and given in its accessible description after the connection and its environment tag (UX-004). In M2 the types are the connection overview (UX-361) and the Firestore types that spec 007 lists; each later service specification lists the types it adds, from its stage. Home, Settings and the Activity view (JOB-121) are places of the shell, opened from the top bar or the navigator, and not tabs. | M2 | U, UI |
| UX-307 | The user MUST be able to rename a tab, and to return it to its automatic title. A custom title is kept when the tab is restored (UX-024). | M2 | U, UI |
| UX-308 | The user MUST be able to reopen recently closed tabs, most recent first, by shortcut (section 10) and from a menu named **Recently closed** that lists at least the last 20 tabs closed in the session, each with its title, connection and environment tag. A reopened tab returns to its pane, or to the focused pane when that one is gone, with its connection, path, query, local filter and view, not loaded (UX-024); once loaded, it scrolls back to where it was as far as the loaded page reaches. The list is kept in memory only and is empty after a restart. | M2 | U, UI |
| UX-309 | The user MUST be able to change the connection of a tab in place, by **Change connection** in the tab's context menu and the palette, which lists first the connections of the same project ID, then the other connections tagged Local, then the rest, each with its environment tag. The path, query, view and database ID are kept; when the target connection is not known to have that database (CON-111), the tab says so and offers the target's databases. A tab with an unsaved edit asks first (UX-365). The tab's environment marking and read-only state change at once (UX-004, SEC-050, SEC-110), its results are cleared, and no request is sent until the user loads or runs, not even to learn whether an emulator is there. A tab of type Query result (FS-300) names the connection of each of its targets, so **Change connection** is disabled there with that reason. The local filter is kept only for the same connection and database: the dialog says that it goes. The places the tab showed before (UX-023) keep the connection they were visited with. | M2 | U, UI |
| UX-310 | The user MUST be able to move focus to the next and previous pane, and move the current tab to the next pane, by shortcut and from the tab's context menu. | M2 | U, UI |
| UX-311 | A tab's toolbar MUST offer **Clear results**, which empties the loaded results and frees their memory while keeping the query, the local filter and the view settings. | M2 | UI |
| UX-312 | **Peek** MUST show an item (in M2 a document or a saved query; from their stages a user, a file or a node) in an overlay above the current tab, read-only, leaving the tab's query, selection and scroll position unchanged. It opens from the item's context menu, by `Shift+Space` on the focused item, by a click with Alt (Option on macOS) held, from the path bar, and from a reference's preview (FS-204); from M11 also from global search and bookmarks. A document already loaded in the tab is shown from memory; otherwise it is read once with `firestore.documents.get` and counted (FS-140). The read is announced first: the menu entry says that it is one read, and the shortcut and the click with Alt open the overlay with that sentence and a button that reads. Escape closes it and returns the focus (UX-121). **Open in tab** promotes it to a tab, and from M11 on desktop **Open in window** to a window. In the Compact class it is a full-screen sheet (UX-045). | M2 | UI |
| UX-313 | The context menu of every item MUST offer Open, Open in new tab, Open in new window (desktop), Peek, Bookmark, Copy path, Copy ID and Copy link, each as soon as its feature exists. | M11 | UI |
| UX-314 | Each segment of the path bar (UX-027), those that its menu lists and the last one included, MUST have a context menu with Open, Open in new tab, Peek and Copy path up to this segment, and from M11 Bookmark; each is reached by keyboard (UX-121). On a segment that is no item to peek at (a database or a collection), Peek is not available and says why (UX-312). Editing the path inline MUST pre-select the last segment when it is a document ID, and on a collection MUST place the caret after a trailing slash ready for a document ID. | M2 | UI |
| UX-315 | Searching the text of every view is held by UX-108, and MUST be done as that row says. | M2 | UI |
| UX-316 | The command palette (UX-025) MUST group its entries as Recent, Commands, Go to, Saved queries, Query history and Utilities, in that order. A typed first character restricts it to one group (`>` Commands, `@` Go to, `*` Saved queries, `~` Query history, `!` Utilities, `#` Recent), shown as a chip that Backspace removes. Go to lists open tabs, connections, and the databases and collections of every connection held in `known_names`, read with `known_names.list` and without a remote request, each labeled with its connection and environment tag. Choosing a saved query or a run of the history opens it in the builder and sends no request. | M2 | UI |
| UX-317 | The palette's Utilities MUST generate locally, from the `Random` and `Clock` ports and without a request, through `utilities.ids.generate`: a UUID version 4; a short ID of 8 characters drawn from `A`–`Z`, `a`–`z` and `0`–`9`; a Firestore-style document ID (FS-080); and an integer in an inclusive range the user gives within the signed 64-bit range, refused when the lower end is above the upper (`utilities.ids.range_invalid`). It MUST also generate a UUID version 7, a NanoID, a KSUID and a Realtime Database push ID, in the formats KC-149 records once that entry is settled; until then those four are listed as unavailable with the reason (UX-083). The result is copied to the clipboard (SEC-033) or inserted into the focused text field, at the user's choice. | M2 | U, UI |
| UX-318 | Pasting into the command palette or Go to path (UX-026) a Firebase console URL for a Firestore document or collection, an Authentication user, a Cloud Storage object or folder, or a Realtime Database node, or a FireCraft link (UX-333), MUST open the matching item in a connection for that project: the user chooses when several match, and is offered to add a connection when none does. A URL that FireCraft cannot map MUST be reported as such, never guessed (KC-188). | M9 | U, UI |
| UX-319 | A collapsed navigator MUST be revealable for a moment, by resting the pointer at its edge of the window or by shortcut, and MUST hide again when focus leaves it. The tap equivalent of UX-044 applies. | M11 | UI |
| UX-320 | Each connection MUST have a home view that lists its services, bookmarks, saved workspaces, dashboards and recently opened items, and shows the first step for any service that has nothing yet (UX-160). | M11 | UI |
| UX-365 | An edit that is not yet saved, in a cell, the tree, the inspector or the JSON editor, MUST be marked on its tab by a dot and by "unsaved changes" in the tab's accessible description. Closing the tab, changing its connection (UX-309), opening another resource in it or going back or forward (UX-020, UX-023), clearing or loading its results again (UX-311), running a query and showing the paths without a document in it, and quitting the app MUST first ask, in one confirmation (UX-162) that names the documents concerned, whether to save, discard or cancel; **Save** saves each edit as editing does (FS-087, FS-088) and goes on only if every save succeeded. **Save** here sends without showing the difference of FS-086 first; what the safety policy asks about (SEC-052), and a document that changed meanwhile (FS-088), is still asked about for each edit. The question that closing the window brings up stands in front of any dialog that is open, and cancelling it leads back to that dialog as it was. Unsaved edits are held in memory only and are not restored after a restart (SEC-091). On the web, while an edit is unsaved, the page registers a confirm-before-leave request with the browser, by setting `window.onbeforeunload`, and removes it by clearing that property as soon as no edit is unsaved, so that it stands in the way of nothing else (LOC-069); where a browser shows no such prompt (KC-581), the unsaved mark is the only warning. A browser test reads `window.onbeforeunload` and shows the request made and removed; whether a test can see the prompt itself is part of KC-581, and until it can, the release checklist's by-hand script shows it. | M2 | U, UI, W, M |
| UX-366 | From M2, the navigator of an open connection MUST show an entry named **Firestore**, and the connection's overview (UX-361) MUST offer **Open Firestore**; both show the connection's databases in the navigator (FS-001). When the last connection test found Firestore unreachable (CON-002), the navigator shows that result with its time, the cause, the next step and **Try again**, which sends the listing of FS-001, and sends nothing before; when the listing fails (CON-041), it shows the same in place of the databases. In both cases the entry carries a warning mark and the cause in its accessible description; neither is hidden. An emulator connection with no Firestore emulator address shows the entry as unavailable with that reason (UX-083). | M2 | UI, E |

## 5. Responsive layout

Widths are in logical points of the app window or browser viewport, divided by the interface
scale (UX-068). This is the **layout width**: the space the layout really has. A window 1280 points
wide at a scale of 200% has a layout width of 640 points and is laid out as Medium.

| Class | Width | Layout |
| --- | --- | --- |
| **Compact** | below 640 | One region at a time. Navigator, workspace and inspector are pages with back navigation. Tables show as cards. No splits. |
| **Medium** | 640 to 1023 | The workspace is visible. The navigator and inspector open as overlay drawers. Splits allowed. |
| **Expanded** | 1024 to 1439 | Navigator and workspace are visible. The inspector opens as a side panel that narrows the workspace, or as an overlay. |
| **Wide** | 1440 and above | All regions visible side by side. |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-040 | The layout MUST adapt between the four classes as the window is resized, without restarting, losing state or losing focus. | M0 | UI |
| UX-041 | Every feature MUST remain reachable in every class. A feature may move (for example into a menu or a full-screen page) but MUST NOT disappear. | M0 | UI |
| UX-042 | A screen MUST NOT require horizontal scrolling of the whole window at any layout width from 360 points up. Tables scroll horizontally inside their own area. Below a layout width of 360 points (a narrow window at a large interface scale) the layout MUST stay 360 points wide and the window MUST scroll sideways over it, with every control still reachable by keyboard and by pointer. The app asks its host for a minimum window size of 360 by 320 layout points (320 leaves the narrowest layout its bars and a workspace of several rows, and fits a 1366 by 768 screen at an interface scale of 200%) and states it once: the host applies the interface scale and the display scale, and the app asks again only when a changed scale is in force, at its next frame after a change of display. | M0 | UI |
| UX-043 | In the Compact class a table MUST default to a card list that shows each row's identifier and the fields its service specification names (for Firestore, FS-021), with a control named **Show as table** that switches to the scrolling table and back; the choice is kept per tab. | M2 | UI |
| UX-044 | With a touch or other coarse pointer, interactive targets MUST be at least 44 by 44 points and hover-only affordances MUST have a tap equivalent. | M0 | UI |
| UX-045 | Dialogs MUST fit the viewport at every class, becoming full-screen sheets in Compact, and MUST keep their primary and cancel actions visible without scrolling. | M0 | UI |
| UX-046 | UI snapshot tests MUST render every main screen (Home, each view of the workspace, Settings, and one dialog with a form) at 360, 800, 1280 and 1920 points wide in both themes, and every other dialog, step and error state at least at 360 points in the dark theme and at 1280 points in the light one. | M0 | UI |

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
| UX-065 | Fonts and icons MUST be embedded in the build. The app loads none from another origin (SEC-071); from M11 the web build may serve further font files from its own origin, fetched only when the user asks for them (UX-067). Their licenses are recorded in `NOTICE` and the third-party license bundle. | M0 | U, R |
| UX-066 | Data MUST be shown exactly as stored. A value MUST carry a mark named **Shown approximately**, whose tooltip says why, when it holds a character that no available font has a glyph for (UX-067), when a display setting shows it with less precision than it has (UX-212), or, until KC-087 records how the toolkit shapes them, when it holds a right-to-left character (Unicode bidirectional class R or AL), or a combining mark (general category Mn or Mc) whose Script property is none of Latin, Greek, Cyrillic, Common and Inherited, or is Common or Inherited and follows a base character whose script is none of Latin, Greek and Cyrillic. By this rule a variation selector after an emoji (U+FE0F, category Mn, Script Inherited, after a character of Script Common) is marked, deliberately, since the toolkit may not draw the selector. Such a value MUST still copy, export and round-trip unchanged: a test feeds such values through every view and every copy and export path and compares the bytes. | M2 | U, UI |
| UX-067 | On desktop, text in a script that the embedded fonts do not cover MUST be drawn with a font installed on the system that covers it, found as KC-580 records, loaded the first time such text is drawn and kept for the session. A font file larger than 32 MiB is not loaded: when every installed font that covers a script is larger than that, text in the script is drawn as when no font covers it, as a replacement mark with the mark of UX-066. KC-580 records the size of the covering font for each script of the web test's list below on Windows and on macOS. Until KC-580 is settled, which is the first task of this row, no system font is loaded and such text carries that mark. On the web, in M2 the build serves no further font file, and text in a script the embedded fonts do not cover is drawn with the mark of UX-066. From M11 the build MAY serve further font files from its own origin (SEC-071, UX-065), fetched all together when the user turns on **Download fonts for all scripts**, and never on account of the data shown; SEC-093 names these requests, and every such file is listed with its license in `NOTICE`. A character that no available font covers, on either platform or while a font file cannot be fetched, is drawn as a replacement mark and its value carries the mark of UX-066. A web test MUST display one record in each of Arabic, Hebrew, Devanagari, Thai, Han, Hiragana and Hangul and find that the build made no request for a font file. A desktop test MUST show, with a folder of fonts that the test supplies in place of the system's, that text in a script a font there covers is drawn with that font, and that text in a script none there covers carries the mark. | M2 | UI, W |
| UX-068 | The interface scale MUST be adjustable from 80% to 200% by setting and by shortcut, in addition to honoring the operating system's display scale. | M0 | UI |
| UX-344 | The app MUST offer a second dark theme, **Midnight**, with blue-black surfaces, alongside Light, Dark and System; System MUST let the user choose which dark theme it uses. Midnight passes the contrast test of UX-064 and appears in the gallery and snapshots (UX-082, UX-046). | M11 | U, UI |
| UX-345 | The user MUST be able to choose the accent color from a set of accent tokens, each of which passes UX-064 in every theme. The environment colors MUST NOT change with the accent. | M11 | U, UI |
| UX-346 | Data values MUST be shown in the monospace face by default. Display settings (UX-212) MUST let the user switch data views to the interface face (`appearance.data_font`: `monospace`, the default, or `interface`) and choose the data text size (`appearance.data_text_size`: 12, 14 or 16 points, default 14, the sizes of the type scale's `mono-small`, `mono` and `body` tokens). | M2 | UI |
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
| Confirmation | A dialog for risky actions; see UX-162 |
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
| UX-084 | A text field MUST let the user move, select and delete by character, by word and to either end from the keyboard, place the caret, select a word and select by dragging past the field's edge with the pointer, undo and redo, and copy, cut and paste. A character with its accent is one step. A field of one line never puts another character in place of a pasted line break, nor leaves one out without a word where it can be meant: where a name, an ID, a path or a string is entered, a paste with a line break, one at its end included, is refused whole, says why at the field, and for a name or a string says where such a text can be written if FireCraft has such a place; where a number, a time or a text to search for is entered, line breaks at the end of the paste are left out, and a paste with others is refused in the same way. A line break is every character that ends a line by the rules of Unicode. A field of several lines for JSON takes a pasted text as UX-112 says. A text longer than its field scrolls so that the caret stays in view. A paste that would pass the field's limit is refused whole and changes nothing. | M0 | UI |
| UX-085 | An area whose content is larger than the area MUST show a scroll bar in each direction in which it overflows, and in no other. The bar's thumb stands where the shown part stands in the whole, and dragging it never scrolls past either end. Bringing an item into view scrolls no further than it must, and shows the start of an item that does not fit. | M0 | UI |
| UX-086 | In a menu and in an open list of choices, typing MUST move to the next entry that begins with what was typed, starting again from the first after the last. | M0 | UI |

## 8. Shared data views

The services share the same views of data, so that a table of documents, users or files behaves the
same way everywhere.

A **resource pattern** is the path of a collection within a database with every document ID
replaced by a wildcard, written `{}` or with a name in braces, as saved queries write it (FS-056):
`users/u1/orders` and `users/u2/orders` both have the pattern `users/{}/orders`, and
`users/{uid}/orders` is the same pattern, since a wildcard's name takes no part in matching. A
collection-group query has the pattern `**/` followed by its collection ID (`**/orders`). The
pattern names neither the connection nor the database, so what is kept per pattern (column layouts,
previews and saved views: UX-101, UX-208, UX-209, UX-213) is shared by every connection and
database. Each later service specification gives the form of its own patterns.

### Table

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-100 | The table MUST render only visible rows and columns and meet ARC-061 with 100,000 rows. | M2 | B |
| UX-101 | Columns MUST be resizable, reorderable by dragging and by **Move left** and **Move right** in the header's menu (UX-205), hideable, and pinnable to the left edge, from that menu and from a column chooser named **Columns**, which offers a search field when the view has more than eight columns. The identifier column is pinned by default; it can be unpinned but not hidden. When the pinned columns would leave too little room for the others, they scroll with the others until the table is wider. The column layout (order, widths, visibility, pinning and splitting, UX-106) is remembered per resource pattern (section 8), shared by every connection and database, in the `saved_views` family through `data_views.layouts.save`. A view of a pattern opens with the pattern's default saved view when there is one (UX-213), otherwise with the remembered layout, otherwise with the automatic layout (UX-201). | M2 | UI |
| UX-102 | The table MUST distinguish a field that is *absent*, one that is *null* and an empty string, in text and to assistive technology: an absent field is an empty cell whose accessible value is "absent"; null shows `null` with the null type's icon and the accessible value "null"; an empty string shows the label of `appearance.empty_string_label` (UX-212, default `""`) and the accessible value "empty string"; the label is drawn with a mark of its own, so that a string whose text equals the label is told apart from it without colour (UX-123). | M2 | UI |
| UX-103 | Clicking a column header MUST sort the loaded rows when every row of the result is loaded, and say "Sorted loaded rows". When more rows may exist (FS-009), or documents of the result cannot be read (SEC-061), it MUST instead open a menu at the header that offers **Sort loaded rows only**, labeled "Loaded rows only" as a local filter is (FS-053), and **Sort on the server**, which adds the order to the query and runs it again, and says that this reads the first page again and may need an index (FS-051, FS-209), and, when the query as it is written differs from the one that was run last, that it runs the query as it is written now. It never sorts only the loaded rows without saying so. | M2 | UI |
| UX-104 | Rows MUST be selectable singly (a click, or Space on the focused row), by range (Shift with a click or with the arrow keys) and by toggling (`Mod` with a click), and all at once by **Select all loaded** (`Mod+A`), which states the count. From M3, where the source supports it, **Select all that match** is offered as a separate choice that states its count or that the count is not known (JOB-251, FS-123). | M2 | UI |
| UX-105 | Cells MUST be navigable with the arrow keys, Home, End, Page Up and Page Down; copyable singly or as a block, by `Mod+C` as tab-separated text, one row per line, with each value in its plain JSON form (JOB-044), except that a string is written as its own text and takes the JSON form only when it is empty, begins with a quote or holds a tab or a line break, an absent field being written as nothing; and by the copy-as-JSON shortcut of section 10 as Typed JSON (JOB-040), a list with one map per row of the copied fields, each field under its own name and never under its path as written, the fields of a column shown as nested columns (UX-106) as nested maps, and the identifier column under the name `__id__`, which no field can have (KC-482); a copy of whole rows takes the columns that are shown, in their order, and when columns are hidden (UX-101) says how many it is without; and editable in place where the service allows it (for Firestore, FS-095), started by Enter, F2 or a double click, committed by Enter or `Mod+S` and cancelled by Escape. The clipboard is written only as SEC-033 says. | M2 | UI |
| UX-106 | Nested maps MUST be viewable both collapsed into one cell and expanded into one column per nested field, per column, at the user's choice. While any loaded row holds a value that is not a map in a column expanded this way, the column itself stays shown beside its nested columns and shows that value with its type, so that no value of a row is hidden. | M2 | UI |
| UX-107 | A value wider than its cell, or longer than 1,000 characters, MUST be shown truncated with an ellipsis, and the cell's accessible value gives its full length. **Expand value**, in the cell's context menu or by a click on the ellipsis, shows the whole value in a scrollable popover over the table, from which it can be copied; Escape closes it. A value larger than 1 MiB is shown there as UX-111 says. | M2 | UI |
| UX-108 | **Find** (`Mod+F`) MUST search the text the focused view displays (formatted as UX-212 says) over all its loaded content, rows and nodes scrolled out of sight included: in M2 the table, the tree, the JSON view and the inspector, and every view of a later stage as it arrives (the Storage listing in M5, the Realtime Database tree in M6). It ignores case unless **Match case** is on, highlights every match by a frame as well as color and the current match more strongly, shows "N of M", steps to the next and previous match with the keys of section 10, closes with Escape, and says that it searches loaded content only. What only says something about the content is not searched: the names of types and the counts of what a map or an array holds. A column that the user hid is not searched either, and the bar says how many there are; a column for which a card has no room is searched, and the card of the current match shows the field that matches. A cell or a node counts as one match however often it holds the text; the JSON view counts every occurrence. The current match stays on its cell or node when rows are added or the order changes, and in the JSON view on the same occurrence in the same field of the same document, whatever line it is then on; when that cell, node or occurrence is gone, the nearest match after it becomes current. While a cell is being edited (UX-105), opening Find ends the edit when nothing was changed; a changed cell stays the one that is edited, whatever match becomes current, and while it is out of view a line names it and leads back to it. It is one find bar for every view; UX-315 is held here. | M2 | UI |
| UX-200 | The column chooser MUST let the user add a column for any field path, including a nested path and a field that no loaded row has yet. A field path is typed with a dot between segments and backquotes around any segment that does not match `[A-Za-z_][A-Za-z0-9_]*`, a backquote or a backslash inside it escaped with a backslash, the form that templates share (UX-210). Firestore's own form quotes a segment with backquotes (KC-480); the backslash escape is FireCraft's own. The column is matched against loaded documents only, so the form never reaches the server. Rows that lack the field show it as absent (UX-102). | M2 | UI |
| UX-201 | Column widths MUST be set automatically from the header and the values of the first page loaded, between 64 and 480 points, unless the user turned on fixed-width columns in Settings (`appearance.fixed_column_width`, default off; width `appearance.column_width`, from 64 to 480 points, default 160). Dragging a column edge resizes the column, and double-clicking the edge returns it to the automatic width. Widths are remembered as UX-101 says. | M2 | UI |
| UX-202 | The user MUST be able to sort by several columns, adding a column with a modifier-click on its header or from the header's menu (UX-205), which the keyboard reaches as it reaches a column's width (UX-121); each header shows its direction and its position in the sort, and UX-103 applies to the whole sort. Sorting loaded rows MUST put absent before null, order values of different types as the server does (KC-489: null, boolean, number, timestamp, string, bytes, reference, geopoint, array, vector, map), compare values of one type as KC-489 says (integers and doubles by value, strings by their UTF-8 bytes), and order identifiers that hold only digits before the others and by numeric value. Two things are FireCraft's own, and the view says so when the sort involves them: a row that lacks the field, which an ordered query on the server leaves out (KC-490), is shown first, in both directions; and the numeric order of identifiers that hold only digits. | M2 | U, UI |
| UX-203 | A service MAY supply metadata columns (for Firestore, FS-203). They MUST be offered in the column chooser and hidden by default. The columns, metadata included, that a new view of a resource pattern shows are those of the pattern's default saved view (UX-213) when it has one. | M2 | UI |
| UX-204 | Cells and tree nodes that hold a map or an array MUST be able to show a one-line preview, `{key: value, …}` or `[value, …]`, of as many leading entries as fit, truncated per UX-107. It is on by default, switched in Settings (`appearance.inline_previews`) and per view from the view's toolbar. | M2 | UI |
| UX-205 | Each column header MUST have a menu with: sort ascending, sort descending, filter by this column, hide, pin, move left and right, split or unsplit a map column (UX-106), unsplit all, and the field actions the service allows (FS-218). **Filter by this column** opens a condition on that field: for a collection or a query it is added to the query builder and runs when the user runs the query; for a result that cannot be queried again it is a local filter (FS-053). The view says which it did. | M2 | UI |
| UX-206 | Pasting tab-separated text into a cell or a block of cells, at most 1,000 cells (`table.paste_too_large` above), MUST parse each value with the editor of the type of the value it replaces (FS-023), and for an absent field as the type the user chooses once for the paste. When any value does not parse, the values are listed with their cells and nothing is applied (`table.paste_unparsed`). A cell that holds a value FireCraft does not edit (FS-094) takes no pasted value, whatever the text: it is listed with the values that did not parse, with that reason, and so is a pasted text that reads as such a value, whatever cell it is for. A view that is not editable (UX-105) takes no paste at all. A block that does not fit into the loaded rows and the shown columns from the focused cell is refused whole, with the size of both (`table.paste_does_not_fit`). A field in quotes as a spreadsheet writes it, a tab or a line break inside and a quote doubled, is read as one cell; a string in the JSON form is read back only where a copy would have written that form (UX-105), so that a pasted text in quotes is otherwise the text with its quotes, as typing it gives. A pasted map or array is read as Typed JSON, and a text equal to the plain JSON form of the value it would replace leaves that value as it is, and so does every part of a map or array whose plain JSON did not change, so that a copy pasted in place changes nothing. An empty text over a field the row lacks writes nothing. A cell of a nested field whose parent in that row is not a map takes no paste. The changes are shown as a difference (UX-114) and applied only after confirmation, under the rules of editing in place: a paste into one document is an edit of it (FS-087, FS-088), and a paste into several is one change of several documents, the command `firestore.documents.update_many`, with the limit and outcome of FS-218, confirmed as SEC-052 says. A paste over existing values is `destructive` (ARC-032), because its values come from the clipboard and not from the user's typing: its invocation says that its values were pasted, in the parameter `valuesFrom` (spec 007, section 9), and the engine computes its effect from that. A test MUST show that a paste over values on a Production connection is computed `destructive`. The clipboard is read only as SEC-033 says. | M2 | U, UI, C |
| UX-207 | Rows and tree nodes MUST be selectable by dragging a rectangle, which Escape cancels. When the result is loaded again (run or refresh), the selection MUST be cleared. | M2 | UI |
| UX-217 | The user MUST be able to copy the values of one or more columns from the selected rows as CSV, JSON or JSON Lines, with an option to keep only unique values. Columns that are hidden (UX-101) are not among them, and the menu that offers the copy says how many it is without. CSV follows RFC 4180 with a header row of field paths and each value in its plain JSON form (JOB-044), labeled as not preserving types; JSON and JSON Lines are offered as Typed JSON (JOB-040) or as plain JSON, labeled likewise. The identifier column, when it is among the columns copied, has the header and the name `__id__` in every form (UX-105), never a translated word. The CSV neutralizes what a spreadsheet would run as a formula, as SEC-062 says. | M2 | U, UI |

### Tree, JSON and value editing

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-110 | The tree view MUST load children lazily, render only visible nodes, show each node's type, and support keyboard expansion and collapse. Scrolling a tree of 100,000 expanded nodes MUST hold the frame times of ARC-061. | M2 | UI, B |
| UX-111 | The JSON view MUST offer syntax coloring, folding, search (UX-108) and copy, and for a value whose JSON text is at most 1 MiB (1,048,576 bytes, measured on the text as the view writes it, not on the document) show it within the 100 ms of ARC-064 and scroll within the frame times of ARC-061. Above 1 MiB of JSON text it shows a warning, turns off coloring and folding, and keeps search and copy. The JSON view of a result is read-only and says so in a banner, which offers editing as Typed JSON where the service allows it (FS-086). | M2 | UI, B |
| UX-112 | JSON editing MUST validate as the user types, mark the position of an error, and refuse to save invalid input, saying why. A text that is pasted into it keeps the value of every string: a tab in a string, and the line separator or paragraph separator (U+2028, U+2029) that JSON allows there, are written as their escapes (`\t`, `\u2028`, `\u2029`). A line break in a string stays one, and is refused as the invalid JSON it is. Outside of strings a tab becomes an indent of two spaces, and a character that ends a line a line break. | M2 | UI |
| UX-113 | Each data type MUST have a dedicated editor that prevents invalid values and makes the type explicit. Changing a value's type is a deliberate, separate action. | M2 | UI |
| UX-114 | A diff view MUST compare two versions of a record field by field, by field path with nested maps and arrays included, and two texts line by line, side by side or inline at the user's choice, marking additions with +, removals with − and changes with ~ as well as color, and exposing each difference with its kind and path to assistive technology. Each value is shown with the name of its type beside it. A value that holds no others is written whole in one line as it is read (`36.0`, `-0.0`, `NaN`, a timestamp in RFC 3339, a reference as its path, bytes in base64), so that the integer 36 and the double 36.0 look different; Typed JSON (JOB-040) is used for maps, arrays and vectors and what is inside of them. Each version is named by what it is: for the undo of a change "before the change" and "now", and for making a change again "as the change made it" and "now". Where a value is too long to show whole, what is shown MUST include the first place where the versions differ, with the character at which they do; the view says how many further places differ, or, where they were not counted exactly, that there are more without a number, and leads to each of them. Where the user chooses between their version and the one there is now (FS-088), any two of the three versions that differ MUST look different, and the view says which two are equal. **Next difference** and **Previous difference** step through them. It is used for conflicts, undo previews and the previews of changes to several items. | M2 | U, UI |
| UX-208 | The tree MUST offer **Expand all** and **Collapse all** on a node, in its context menu. Expand all expands every node below it and loads the children not yet loaded; when the nodes to load would need more requests than `behavior.expand_all_requests` (default 20, from 1 to 1,000), it first states that number, says that deeper levels may need more, and asks. It can be cancelled, keeping what loaded. The name column MUST size to its content, be resizable by dragging, keep its width per resource pattern in the layout of UX-101, and return to automatic width on double-click. | M2 | UI |
| UX-209 | Each collapsed record node in the tree MUST show a one-line preview chosen by the user: none (the default), the whole record truncated per UX-107, chosen fields, or a template (UX-210). The choice MUST be settable app-wide in Settings (`appearance.record_preview`) and per resource pattern, from the column header, the toolbar or the context menu; a choice per pattern is kept in the pattern's layout (UX-101) and applies to every path that matches the pattern. | M2 | UI |
| UX-210 | A preview template MUST be read as text in which `{path}` writes the value at a field path (the form of UX-200, with `[n]` for an array index); `{$id}`, `{$path}`, `{$createTime}`, `{$updateTime}`, `{$readTime}` and `{$size}` write the system fields the service defines (for Firestore, FS-203); `{path\|format}` formats a timestamp with a pattern of UX-212 or a number with a fixed count of fraction digits (`{total\|.2}`); and `{{` and `}}` write a brace. A missing field writes nothing. A template that does not parse MUST show its error and its position where it is edited (`previews.template_invalid`), and its output is inert text (SEC-030). | M2 | U, P, UI |
| UX-211 | Values in the tree view MUST be editable in place under the same rules as the table (UX-105) and the inspector. | M2 | UI |
| UX-214 | A panel view MUST show a path as adjacent columns, one per level (collection, document, subcollection, fields), each loaded progressively with its own filter and context menu, and MUST let the user switch the focused panel to the table, tree or JSON view. A panel's filter matches the loaded IDs only, as a local filter does (FS-053). Panels scroll sideways when they do not fit; in the Compact class one panel is shown at a time, with **Back** to its parent. | M2 | UI |
| UX-216 | The JSON editor MUST offer a Format action, a line-wrap toggle, and opening a URL in a string value through SEC-032. | M2 | UI |
| UX-218 | The tree view MUST offer selection of items under different parents, turned on for a tree by **Select across parents** in its toolbar, off by default, not kept after the tab is closed and not restored with the tab (UX-024); while it is on, a click with `Mod` held adds an item of any parent, and **Add to selection** in the focused item's context menu (UX-028) adds the focused one. It has no shortcut. Every action offered on such a selection MUST state that it applies to each selected path. | M2 | UI |

### Display options and saved views

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-212 | Display settings MUST offer, each with its default: timestamp format (`appearance.timestamp_format`: ISO 8601, the default, the locale's, or a custom pattern in `appearance.timestamp_pattern`, default `yyyy-MM-dd HH:mm:ss.SSSSSS`, in which `yyyy`, `MM`, `dd`, `HH`, `mm`, `ss`, `SSS`, `SSSSSS` and `XXX` stand for year, month, day, hour, minute, second, milliseconds, microseconds and offset and text in single quotes is literal), in the time zone of `appearance.time_zone` (ARC-072); number format (`appearance.number_grouping`, default off, which alone decides whether the digits of a data value are grouped, as the locale groups them when it is on, while `appearance.digit_grouping` of ARC-094 governs only the numbers of the interface itself; `appearance.fraction_digits`, as stored, the default, or fixed from 0 to 6); geopoint format (`appearance.geopoint_format`: decimal degrees, the default, or degrees, minutes and seconds); identifiers shortened to a length from 8 to 40 characters or not shortened (`appearance.id_length`, default not shortened); quotes around strings (`appearance.string_quotes`, default off); the label for an empty string (`appearance.empty_string_label`, default `""`); grid lines (`appearance.grid_lines`, default on); and the data face and size of UX-346. These settings MUST change only what is displayed: copy, edit and export use the exact value (UX-066). Every format keeps the precision a value has (FS-024); one that shows less, such as a pattern without `SSSSSS` or fixed fraction digits that round, marks the value as shown approximately (UX-066). | M2 | U, UI |
| UX-213 | The user MUST be able to save the state of a data view (view kind; columns with order, width, visibility, pinning and splitting; sort; local filter with its values; preview mode) under a name for a resource pattern (section 8), shared by every connection and database; mark one as the pattern's default, which UX-101 then applies first; and apply, rename or delete saved views. A name is unique per pattern, and saving under a name that exists asks to replace it. Saved views are kept in the `saved_views` family (spec 004) through the commands of UX-359 and are not part of a settings export. A saved local filter may hold literal values of remote data, as a saved query may (SEC-091). A saved view MUST keep its local filter's values with the connection's ID and the database ID it was saved on; on any other connection or database the view applies without those values and says so. Removing the connection removes those values (CON-136). A test MUST save a view with a filter on one connection, open it on another, and find no filter value shown. | M2 | U, UI |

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
| UX-121 | Everything MUST be operable by keyboard in a logical order, with a visible focus indicator and no focus trap. Escape closes the topmost overlay and returns focus to what opened it, and never leaves the focus on nothing: when the focus was outside what Escape closes, or Escape closes nothing, the focus stays on its control. In a code field, where Tab indents, Escape releases the focus so that the next Tab moves on. Closing a drawer or a page in any other way (Back, Close, its toggle or its shortcut) does the same; when the control that opened it is not drawn after the close, the focus goes to the region's toggle. When a change of layout class hides the region or the control that holds the focus, the focus goes to the control that opened that region when it is drawn after the change, otherwise to the region's toggle, and never to nothing. A drawer or a page opened from the keyboard (its shortcut, or Enter or Space on its toggle) or from a menu used from the keyboard takes the focus; a side region beside the workspace leaves the focus on its toggle, and opening with the pointer moves no focus. Under a page that covers the workspace nothing can be reached by keyboard or read by assistive technology, and what was there is kept. A menu returns the focus to its button after keyboard use; after pointer use it leaves no focus ring. A shortcut acts only when its own modifiers are held and no other, among Ctrl or Command, Shift, and Alt or Option (the toolkit reports no Windows key outside macOS), so that a key combination that belongs to the system or the browser (`Ctrl+Shift+I`) is never taken for one of the app's; the zoom shortcuts are the exception, because a keyboard layout may need Shift for the plus sign. A shortcut of the app acts once for each press: while the key is held, its repeats do nothing and reach no other control. The zoom shortcuts repeat, as they do in a browser. While a modal dialog is open the focus MUST stay in it, whatever the pointer does; a press on a toast moves no focus. | M0 | UI |
| UX-122 | Contrast MUST meet UX-064 in both themes. | M0 | U, UI |
| UX-123 | Color MUST NOT be the only way any information is conveyed: environment, status, data type, validation and differences also use text, icon or shape. | M0 | UI, R |
| UX-124 | Interface scale from 80% to 200% (UX-068) MUST NOT clip or overlap content or remove functionality. | M0 | UI |
| UX-125 | When the operating system or browser asks for reduced motion, transitions MUST be removed or reduced to a fade. No information is conveyed by motion alone. The desktop app reads the setting on Windows and macOS (KC-236) when it starts, off the interface thread, and draws with motion reduced and without a notice until that first reading arrives, for at most five seconds: after that the setting counts as never read, with the notice below, until the reading arrives, and the reading is still taken then. It reads it again while it draws, at most every two seconds, and a reading that fails after one succeeded keeps the last good reading. The web build reads the browser's `prefers-reduced-motion`. Where nothing reports the setting or no reading has ever succeeded (Linux at this stage, a browser without `matchMedia`, or calls that failed), following the system means full motion, Settings says so beside the Motion setting, and the user can choose reduced motion there. | M0 | UI, U |
| UX-126 | Pointer targets MUST be at least 24 by 24 points (44 by 44 on coarse pointers, UX-044). | M0 | UI |
| UX-127 | A change that happens away from the focus MUST be announced to assistive technology through a live region: politely, results loaded with their count and whether more may exist ("50 documents loaded, more may exist"), a count finished, a save or delete finished or failed, a conflict found (FS-088), the current match of Find (UX-108), and from M3 a job finished; assertively, an error that stops the user's work. On the web this holds as far as UX-132 allows. | M2 | UI |
| UX-128 | Virtualized tables and trees MUST expose to assistive technology the number of rows or items loaded and each visible item's position, and give in the table's or tree's description whether more may exist and, when a count was taken (FS-010), that count. | M2 | UI |
| UX-129 | Validation errors MUST be stated in text next to the field and associated with it. A placeholder is never the only label. | M0 | UI |
| UX-130 | The interface MUST NOT time out on the user, except for the security lock. Confirmations wait indefinitely. A toast that offers Undo stays at least ten seconds and the action remains available in the activity log afterwards. | M2 | UI |
| UX-131 | Before each minor release, a written screen-reader script covering the main journeys MUST be run on Windows and macOS and its result recorded. | M13 | M |
| UX-132 | The web build exposes no accessibility tree to browser assistive technology (KC-086). Its start screen MUST say so and point to the desktop app, until a toolkit version that exposes one is adopted. The web build MAY offer the toolkit's spoken description of the focused control as an experimental setting, off by default. | M0 | W, UI |
| UX-133 | An increased-contrast variant of each theme SHOULD be offered and SHOULD follow the operating system's contrast preference. | M13 | UI |

## 10. Keyboard

`Mod` is Ctrl on Windows, Linux and the web, Cmd on macOS. Browsers reserve some combinations; the
web build uses the alternatives shown. The web column is checked in each tier-1 browser on each
platform before M2 (KC-205): a combination that a browser keeps for itself is replaced or left
without a default, and every action stays reachable from a menu or the command palette. **From** is
the stage of the feature a shortcut invokes, and the shortcut is due from that stage (UX-140).

| Action | Desktop | Web | From |
| --- | --- | --- | --- |
| Command palette | `Mod+K` | `Mod+K` | M1 |
| Go to path | `Mod+P` | `Mod+P` | M2 |
| Database picker (CON-114) | `Mod+Shift+P` | no default; switcher and palette | M2 |
| New tab | `Mod+T` | `Alt+T` | M2 |
| Close tab | `Mod+W` | `Alt+W` | M2 |
| Next / previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` | `Alt+]` / `Alt+[` | M2 |
| Go to tab 1…8 | `Mod+1`…`Mod+8` | `Alt+1`…`Alt+8` | M2 |
| Go to last tab | `Mod+9` | `Alt+9` | M2 |
| Reopen closed tab | `Mod+Shift+T` | no default; tab menu and palette | M2 |
| Back / forward in a tab | `Alt+Left` / `Alt+Right` (Windows, Linux), `Cmd+[` / `Cmd+]` (macOS) | no default; tab toolbar and palette | M2 |
| Focus next / previous pane | `Mod+Alt+]` / `Mod+Alt+[` | same | M2 |
| Move tab to next pane | `Mod+Alt+Shift+]` | same | M2 |
| New window | `Mod+Shift+N` | not offered (UX-302) | M11 |
| Split pane | `Mod+\` | `Mod+\` | M2 |
| Toggle navigator / inspector | `Mod+B` / `Mod+I` | `Mod+B` / `Mod+I` | M0 |
| Context menu of the focused item | `Shift+F10` or the Menu key | same | M2 |
| Run | `Mod+Enter` | `Mod+Enter` | M2 |
| Refresh the view | `Mod+R` | `Alt+R` | M2 |
| Find in view | `Mod+F` | `Mod+F` | M2 |
| Next / previous match (find bar open) | `Enter` or `F3` / `Shift+Enter` or `Shift+F3` | `Enter` / `Shift+Enter` | M2 |
| New item | `Mod+N` | `Alt+N` | M2 |
| Edit / commit / cancel | `Enter` or `F2` / `Mod+S` or `Enter` / `Esc` | same | M2 |
| Select all loaded rows | `Mod+A` | `Mod+A` | M2 |
| Delete selection (asks first) | `Delete` | `Delete` | M2 |
| Copy / copy as JSON | `Mod+C` / `Mod+Shift+C` | `Mod+C` / `Alt+Shift+C` | M2 |
| Copy / paste the query (query builder focused, outside a text field; UX-343) | `Mod+C` / `Mod+V` | same | M2 |
| Zoom in / out / reset | `Mod+=` / `Mod+-` / `Mod+0` | same | M0 |
| Settings | `Mod+,` | `Mod+,` | M0 |
| Keyboard shortcut reference | `F1` | `F1` | M2 |
| User guide | `Shift+F1` | `Shift+F1` | M13 |
| Peek the selected item | `Shift+Space` | `Shift+Space` | M2 |
| Global search | `Mod+Shift+F` | `Mod+Shift+F` | M11 |
| Bookmark the current item | `Mod+D` | `Alt+Shift+D` | M11 |
| Bookmarks | `Mod+Shift+O` | `Alt+Shift+O` | M11 |
| Reload all | `Mod+Shift+R` | `Alt+Shift+R` | M11 |
| Fullscreen | `F11` (Windows, Linux), `Ctrl+Cmd+F` (macOS) | the browser's own | M11 |
| Assistant / assistant request log | `Mod+J` / `Mod+Shift+J` | `Alt+J` / `Alt+Shift+J` | M12 |
| Quit | `Cmd+Q` (macOS), `Alt+F4` (Windows), `Ctrl+Q` (Linux) | not applicable | M0; `Ctrl+Q` M11, with Linux (PRD-060) |

Always-on-top, saving a workspace and the notification center have no default shortcut and can be
bound (UX-350). Undo of the last change has none either: it is offered in its toast (UX-163), in the
Activity view and in the command palette.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-140 | The shortcuts of section 10 MUST work as listed from the stage in their **From** column, which is the stage of the feature each invokes: on desktop, and on the web in each tier-1 browser for the combinations that KC-205 records a browser delivers to the page. Until KC-205 is settled for a combination, its web shortcut is provisional and its action stays in its menu and the command palette; a combination a browser keeps for itself is replaced or left without a default, as the section says. Each shortcut is shown next to its action in menus and the command palette, for the current platform. The defaults are those of the US keyboard layout. A key that types a character while a text field has the focus is that character and no shortcut, whatever modifiers the layout needs for it. On a layout that needs AltGr or Option to type a shortcut's character, as `[`, `]` and `\` do on German and French keyboards, the shortcut may not arrive (KC-582); its action stays in its menu and the command palette, and no other default is given before shortcuts can be changed (UX-350, M11). | M2 | UI, W |
| UX-141 | A shortcut MUST NOT trigger a destructive action without the confirmation that the same action needs when invoked by pointer. | M2 | UI |
| UX-142 | The shortcut reference MUST list every shortcut for the current platform and be searchable. | M2 | UI |
| UX-143 | The user MUST be able to change shortcuts, with conflicts detected (UX-350). | M11 | UI |
| UX-349 | The rule that a shortcut works from the stage of the feature it invokes is held by UX-140, and MUST be met as that row says. | M2 | UI |
| UX-350 | The user MUST be able to assign one or more shortcuts to any command and interface action, including a command with fixed parameters (for example "switch to connection *shop-prod*" or "open bookmark *Unpaid orders*"), remove a default, and reset one or all. A conflict with another binding or, on the web, with a combination the browser reserves MUST be shown before it is saved. It details UX-143. | M11 | U, UI |
| UX-351 | Custom shortcuts MUST be part of the settings export and import (LOC-040). | M11 | U |
| UX-352 | **Reload all** MUST refresh every loaded view in the current window, re-establish live updates and re-check each connection's credential, and say what it reloaded. | M11 | UI |

## 11. Feedback, settings and first run

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-160 | Every view MUST have designed loading, empty, partial and error states. An empty state says what belongs there and offers the action to begin. | M0 | UI |
| UX-161 | A result that is incomplete (a page of a larger set, a limit reached, a partial failure) MUST say so where the result is shown, with the numbers. | M2 | UI |
| UX-162 | Every confirmation MUST use the Confirmation component and state the action; the target connection with its environment tag, and the database; the item by name when there is one, and the count when there are several (SEC-052); and whether the action can be undone and, when it cannot, what cannot be restored (FS-161, JOB-130, JOB-137). Its confirm button names the action and, for several items, the count ("Delete 12 documents"), never "OK". The safe choice has the initial focus, except in a typed confirmation, where the input has it (SEC-112). A confirmation waits until it is answered (UX-130) and is a full-screen sheet in the Compact class (UX-045). | M2 | UI |
| UX-163 | After a change to remote data, a toast MUST report what changed, for several items with the counts of what succeeded, failed and was skipped (PRD-014), and offer **Undo** when the change can be undone, or say why it cannot (JOB-131), including that the capture of before-images is off (JOB-136). A toast that offers Undo or another action is always shown, even when toasts for successful actions are turned off (UX-353), and stays as UX-130 says. | M2 | UI |
| UX-164 | Settings MUST be one searchable screen with sections for Appearance, Behavior, Safety, Privacy, Data and About, and MUST show for each setting its default and a reset. A section that has no setting yet says so in a sentence and shows no placeholder control. About is the last section and is also reachable from the app menu. The search matches a setting's name, description, default and section and the names of its choices, whatever the case. | M0 | UI |
| UX-165 | First run MUST: follow the system theme; show the privacy statement (SEC-093) with the optional release check off; and lead to adding a first connection, with the emulator presented as the risk-free way to try the app. It ends on Home, whose empty state offers this (UX-362). That first run was left is kept as a device-local setting: it is neither exported nor imported, a reset of the settings keeps it, and erasing all data clears it (SEC-092). | M1 | UI, U |
| UX-166 | The About screen MUST show version, build hash, licenses of FireCraft and of every bundled third-party component, and the trademark notice (PRD-041). The build hash is the commit recorded when the app was compiled; a build without one is shown as a development build. The Rust libraries are listed by name, version and license from a list that the build generates from what cargo resolves for each shipped app on every target it is built for, and that the gate refuses when it is stale (`cargo xtask licenses`). The list holds a procedural macro, whose output is compiled into the app, but not a library that only a procedural macro or a build script uses, and not a library that only tests use. The full license texts come with every release as the third-party license bundle (spec 013 section 4), and About names that file after the list: installed with the desktop app, and among each release's downloads for the web app. The list lays out only the rows in view and the current row; it is one stop in the keyboard order, where Up, Down, Page Up, Page Down, Home and End move the current row and scroll it into view, and it is exposed to assistive technology as a list whose current row is its focused item and whose items carry their bounds, their position and the size of the set. About says that the list covers the libraries compiled into FireCraft's apps across all platforms, and that each app's license file holds the texts for what that app contains. When reading the version failed or was cancelled, opening the view again reads it again. | M0 | UI, U |
| UX-353 | The user MUST be able to set where toasts appear (`interface.toast_position`: a corner of the window, default bottom right; in the Compact class toasts always appear at the bottom, full width), how long a toast that offers no action stays (`interface.toast_seconds`: 4 to 30 seconds, default 6), and whether toasts for successful actions that offer no action appear (`interface.success_toasts`, default on). Errors, warnings and every toast that offers an action always appear (UX-163); a toast that offers Undo stays at least the ten seconds of UX-130 whatever the duration set; and a toast stays while the pointer is over it or the focus is in it. | M2 | UI |
| UX-354 | A **notification center** in the top bar MUST list this session's toasts, job outcomes, errors and warnings with their time, show an unread count, and open each entry's source (job, activity entry, view). It is kept in memory and cleared on exit. | M3 | UI |
| UX-355 | After an update, the app MUST show once the release notes of the new version, bundled in the build, and Help MUST show them at any time. Nothing is fetched (PRD-004). | M13 | UI, U |
| UX-356 | The app MUST offer one-time hints for the command palette, peek, environment tags, the safety policy and the cost meter. Each hint is dismissible, never blocks work, and hints can be turned off and reset in Settings. | M13 | UI |
| UX-357 | Help MUST list every feature area with a one-line description, its shortcut and a link to its page in the bundled user guide (PRD-021). | M13 | UI |
| UX-358 | **Help → Report a problem** MUST copy the diagnostics bundle (ARC-082) and, after confirmation, open the project's public issue tracker in the system browser. The app itself sends nothing. | M13 | UI, R |

## 12. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| UQ-1 | Answered 2026-12-19: `eframe` 0.38 exposes no accessibility tree in the browser (KC-086), so UX-132 applies. Checked again at every toolkit upgrade. | M0 |
| UQ-2 | How well does the toolkit shape complex scripts and right-to-left text (KC-087)? This bounds UX-066, which until then marks such text as shown approximately. | M2 |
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
| UX-343 | The user MUST be able to copy the query of the focused query builder to the clipboard, and paste a query from the clipboard into the query builder of any tab of the same service, by **Copy query** and **Paste query** in the builder's menu and the palette, and by `Mod+C` and `Mod+V` while the builder has the focus outside a text field. A copy writes the query JSON of FS-303; a paste accepts the forms of FS-210, is validated before it replaces the current query, and when it cannot be represented is refused with each part that fails, leaving the query unchanged (`queries.paste_invalid`). The clipboard is read and written only as SEC-033 says; on the web it is read only through the paste shortcut, so **Paste query** in a menu asks the user to press `Mod+V`. Files that hold a query are FS-214's, in the one query file format of spec 007. | M2 | U, UI |

## 16. Commands

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-359 | The commands below MUST be registered (ARC-030), each from the stage in its last column. The interface stores nothing itself: the workspace session, the layouts and previews of each resource pattern and saved views are read and written only through these commands, and known names are written by the read commands of each service that see them (spec 007) and read through `known_names.list`. These actions are interface-only (ARC-034), because they change only what is shown or what the clipboard holds: moving, pinning, renaming, duplicating, closing, splitting and focusing tabs and panes, and back and forward (UX-021 to UX-023, UX-305, UX-307, UX-308, UX-310, UX-311); changing a tab's connection (UX-309); Go to path (UX-026); resizing, reordering, hiding, pinning and splitting columns, sorting and selecting loaded rows, expanding a value, adding a column for a field path, and the display options shown in the view, a change made in Settings being `settings.set` (UX-101 to UX-104, UX-106, UX-107, UX-200 to UX-204, UX-207, UX-209, UX-212); Find (UX-108); and copying to the clipboard. These are interface actions that start a service's command, and each maps to it, never to "interface-only": opening a resource and loading a page (the service's read commands, UX-020), **Sort on the server** (UX-103), editing in place (UX-105), the field actions of a column header (UX-205), pasting into cells (UX-206, `firestore.documents.update_many` or the service's update), **Expand all** (UX-208, the service's listing commands) and peek (UX-312, `firestore.documents.get`). From their stages, the notification center (M3) and copying a link (M9) are interface-only too. | M2 | U |

| Command | Effect | Runs as | Confirm | Requirement | Milestone |
| --- | --- | --- | --- | --- | --- |
| `utilities.ids.generate` | local | call | none | UX-317 | M2 |
| `data_views.list` / `data_views.save` | local | call | none | UX-213; a save also renames a view or marks it as the pattern's default | M2 |
| `data_views.delete` | local | call | required | UX-213 | M2 |
| `data_views.layouts.get` / `data_views.layouts.save` | local | call | none | UX-101, UX-201, UX-208, UX-209: the remembered layout and preview of one resource pattern | M2 |
| `workspace_session.get` / `workspace_session.save` | local | call | none | UX-024 | M2 |
| `known_names.list` | local | call | none | UX-026, UX-316 | M2 |
| `search.global` | read | call | none | UX-321 to UX-325 | M11 |
| `bookmarks.list` / `bookmarks.save` | local | call | none | UX-327, UX-328 | M11 |
| `bookmarks.delete` | local | call | required | UX-327 | M11 |
| `workspaces.list` / `workspaces.save` / `workspaces.open` | local | call | none | UX-330 to UX-332 | M11 |
| `workspaces.delete` | local | call | required | UX-330 | M11 |
| `links.resolve` | local | call | none | UX-338; used by the CLI's `open` and the browser companion | M9 |
| `bundles.export` | local | call | none | UX-340, UX-341 | M9 |
| `bundles.import` | local | call | none | UX-342; shows what it will change first | M9 |
