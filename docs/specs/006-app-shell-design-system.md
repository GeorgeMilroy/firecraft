# 006 · App shell and design system

| | |
| --- | --- |
| Status | Draft |
| Version | 0.1 |
| Last updated | 2026-12-19 |

## 1. Purpose

This document defines how FireCraft looks and behaves as a whole: the window layout, navigation,
themes, the design tokens and components every screen is built from, how the layout adapts to size,
keyboard use and accessibility. The service specifications (007 to 010) describe *what* their
screens contain; this document defines *what they are made of*.

## 2. Design direction

FireCraft is a tool people keep open all day next to their editor. It should feel calm, dense
without being cramped, and unmistakably fast.

- **Calm surfaces, one warm accent.** Neutral graphite (dark) and warm paper (light) surfaces. A
  single ember-orange accent marks the primary action and the current selection. Color is otherwise
  reserved for meaning: environment, status, data type.
- **Data first.** Content takes the space; chrome recedes. Controls appear where the pointer or
  focus is.
- **Two type families.** A humanist sans for interface text and a monospace for data, paths, IDs
  and code, so the eye can tell interface from data at a glance.
- **Motion with a purpose.** Short transitions show where something came from or went. Nothing
  animates for decoration.
- **The same in both themes.** Light and dark are designed together and tested together.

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
| **Top bar** | App menu, connection switcher with environment tag, command field, job indicator, activity log, settings |
| **Rail** | One icon per service of the active connection (Firestore, Authentication, Storage, Realtime Database); below them Jobs, Activity and Settings |
| **Navigator** | The resource tree of the selected service, and saved items for it |
| **Workspace** | Tabs, optionally split into panes. Each tab is one view of one resource of one connection |
| **Inspector** | Details of the current selection |
| **Status bar** | Environment, read-only lock, session cost meter, job summary, network state |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-001 | The shell MUST consist of the regions above. Service screens place their content in the navigator, workspace and inspector; they do not create window chrome of their own. | M0 | UI |
| UX-002 | The navigator and inspector MUST be resizable by dragging, collapsible by shortcut and by button, and MUST remember their size and state per breakpoint class: for the session in M0, and across restarts once the store exists (M1). | M0 | UI |
| UX-003 | The connection switcher MUST list all connections in the user's groups and order (CON-061), show each one's environment tag and lock state, and offer search when there are more than eight. | M1 | UI |
| UX-004 | Every tab MUST show which connection it belongs to and that connection's environment tag (stripe, icon and tooltip). Tabs of different connections can sit side by side. | M1 | UI |
| UX-005 | The status bar MUST show, for the connection of the focused tab: the environment tag, the read-only lock, the session cost meter (PRD-016), and a summary of running jobs. | M2 | UI |
| UX-006 | When the app is offline or a connection's credential has failed, a persistent banner in the affected tabs MUST say so and offer the next step. | M1 | UI |
| UX-007 | On desktop the app MUST integrate with the platform: a native title bar or a custom one that keeps native window controls, the macOS menu bar, standard window shortcuts, and, once the store exists (M1), remembered window size and position. | M0 | M |

## 4. Navigation

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-020 | Opening a resource MUST open it in the current tab, or in a new tab with a modifier (Ctrl or Cmd click, middle click) or from the context menu. | M2 | UI |
| UX-021 | Tabs MUST be reorderable by dragging, closable, duplicable and pinnable, with "close others" and "close to the right". When tabs overflow, they scroll and a menu lists them all. | M2 | UI |
| UX-022 | From the Medium breakpoint up, the workspace MUST support splitting into panes horizontally and vertically, moving tabs between panes by dragging, and resizing panes. | M2 | UI |
| UX-023 | Each tab MUST keep back and forward history of the resources visited in it. | M2 | UI |
| UX-024 | On restart the app MUST restore open tabs, splits and selections. Restored tabs MUST NOT issue remote requests until the user focuses them and chooses to load, so that reopening the app costs nothing. | M2 | UI, E |
| UX-025 | The **command palette** MUST open with one shortcut and list, with fuzzy matching: every command available in the current context with its shortcut, open tabs, connections, known resources of the active connection, saved queries and settings. Recently used entries rank first. | M1 | UI |
| UX-026 | **Go to path** MUST accept a typed or pasted resource path for the active service, with completion from names already known locally, and open it. | M2 | UI |
| UX-027 | Every resource view MUST show its full path as an editable breadcrumb with a copy action. | M2 | UI |
| UX-028 | Context menus MUST offer every action that applies to the item under the pointer or focus, and MUST be openable from the keyboard. Every context-menu action is also in the command palette. | M2 | UI |

## 5. Responsive layout

Widths are in logical points of the app window or browser viewport.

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
| UX-042 | A screen MUST NOT require horizontal scrolling of the whole window at any width from 360 points up. Tables scroll horizontally inside their own area. | M0 | UI |
| UX-043 | In the Compact class a table MUST default to a card list showing the row's identifier and its most relevant fields, with a control to switch to the scrolling table. | M2 | UI |
| UX-044 | With a touch or other coarse pointer, interactive targets MUST be at least 44 by 44 points and hover-only affordances MUST have a tap equivalent. | M0 | UI |
| UX-045 | Dialogs MUST fit the viewport at every class, becoming full-screen sheets in Compact, and MUST keep their primary and cancel actions visible without scrolling. | M0 | UI |
| UX-046 | UI snapshot tests MUST render every screen at 360, 800, 1280 and 1920 points wide in both themes. | M0 | UI |

## 6. Themes and tokens

Screens never contain a literal color, size, spacing or font. They use **tokens**. The token values
below are the initial design; the contrast test (UX-064) is the authority, and a value that fails
it is corrected.

### Color tokens

| Token | Role | Dark | Light |
| --- | --- | --- | --- |
| `canvas` | Window background | `#111315` | `#F6F5F2` |
| `surface` | Panels, cards | `#181B1F` | `#FFFFFF` |
| `raised` | Popovers, dialogs | `#1F2328` | `#FFFFFF` |
| `field` | Inputs and other things to type in or press | `#262B31` | `#FFFFFF` |
| `hover` | Hovered row or control | `#2E343B` | `#EEEDE9` |
| `selected` | Selected row or item | accent at 18% over `surface` | accent at 12% over `surface` |
| `border` | Dividers, resting control edges | `#323841` | `#DEDCD6` |
| `border-strong` | Control edges that must reach 3:1 | `#5A6472` | `#8E8B84` |
| `text` | Primary text | `#E8EAED` | `#1B1D21` |
| `text-secondary` | Labels, secondary text | `#B4BAC2` | `#4A4F57` |
| `text-muted` | Hints, placeholders, disabled | `#8A929C` | `#6B717A` |
| `accent` | Primary action, focus, selection | `#FF8A3D` | `#D9480F` |
| `accent-ink` | Text on `accent` | `#1A0F06` | `#FFFFFF` |
| `danger` | Destructive actions, errors | `#F0524F` | `#C92A2A` |
| `warning` | Warnings | `#F2B63C` | `#A66A00` |
| `success` | Success | `#3FBF7F` | `#1E7F4F` |
| `info` | Neutral information | `#4DA3FF` | `#1C6DD0` |
| `env-production` | Production tag | `danger` | `danger` |
| `env-staging` | Staging tag | `warning` | `warning` |
| `env-development` | Development tag | `info` | `info` |
| `env-local` | Local tag | `success` | `success` |

Data-type colors (string, number, boolean, null, timestamp, reference, geopoint, bytes, array, map,
vector) are a separate token group used only in data views, always paired with a type icon or label.

### Scale tokens

| Group | Tokens |
| --- | --- |
| Type (points) | `display` 24 semibold · `title` 18 semibold · `heading` 15 semibold · `body` 14 · `small` 13 · `caption` 12 · `mono` 13 · `mono-small` 12 |
| Line height | 1.45 × size for wrapped text; single-line controls center their text |
| Spacing | 2 · 4 · 8 · 12 · 16 · 24 · 32 · 48 |
| Corner radius | 4 (rows, chips) · 6 (controls) · 10 (cards, dialogs) |
| Control height | `compact` 24 · `regular` 32 · `large` 40 |
| Row height | `compact` 24 · `comfortable` 32 |
| Icon size | 14 · 16 · 20 · 24 |
| Motion | 120 ms standard · 200 ms for panels and dialogs · ease-out |
| Focus ring | 2 points in `accent`, offset 2 points, never clipped |
| Elevation | Two levels: popover, dialog |

**Fonts.** Inter for interface text and JetBrains Mono for data and code, both under the SIL Open
Font License and embedded in the app. **Icons.** Lucide, under the ISC license, embedded.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-060 | The app MUST offer Light, Dark and System themes. System follows the operating system or browser and changes live when it changes. | M0 | UI |
| UX-061 | Switching theme, density or scale MUST take effect at once, with no restart and no loss of state. | M0 | UI |
| UX-062 | Every color, size, spacing, radius, duration and font in the `ui` crate MUST come from a token. A test MUST scan the `ui` sources outside the token and component modules and fail on a color literal, or on a numeric literal other than 0 and 1 used as a size, spacing, radius or duration. | M0 | U |
| UX-063 | A density setting MUST offer Comfortable and Compact, changing row and control heights consistently everywhere. | M0 | UI |
| UX-064 | A test MUST compute contrast for every text token against every surface token it may appear on, in both themes, and fail below 4.5:1 for text and 3:1 for control edges, icons that carry meaning, and focus rings. | M0 | U |
| UX-065 | Fonts and icons MUST be embedded in the build. The app loads none from the network (SEC-071). Their licenses are recorded in `NOTICE` and the third-party license bundle. | M0 | U, R |
| UX-066 | Data MUST be shown exactly as stored. Where the interface cannot render a script or character well, the value MUST still copy, export and round-trip unchanged, and the cell MUST indicate that rendering is approximate. | M2 | U, UI |
| UX-067 | On desktop, text in scripts not covered by the embedded fonts MUST fall back to fonts installed on the system. On the web, additional font coverage is loaded on demand from the app's own origin. | M2 | UI, W |
| UX-068 | The interface scale MUST be adjustable from 80% to 200% by setting and by shortcut, in addition to honoring the operating system's display scale. | M0 | UI |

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

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-080 | Every component MUST define and visibly render its states: rest, hover, pressed, focused, selected, disabled, invalid and busy, as applicable. | M0 | UI |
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
| UX-108 | **Find in view** MUST search the loaded rows, highlight matches and step through them, and MUST say that it searches loaded rows only. | M2 | UI |

### Tree, JSON and value editing

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-110 | The tree view MUST load children lazily, render only visible nodes, show each node's type, and support keyboard expansion and collapse. | M2 | UI, B |
| UX-111 | The JSON view MUST offer syntax coloring, folding, search and copy, and stay responsive for a value of 1 MiB. Larger values are shown with a warning and reduced features rather than freezing. | M2 | UI, B |
| UX-112 | JSON editing MUST validate as the user types, mark the position of an error, and refuse to save invalid input, saying why. | M2 | UI |
| UX-113 | Each data type MUST have a dedicated editor that prevents invalid values and makes the type explicit. Changing a value's type is a deliberate, separate action. | M2 | UI |
| UX-114 | A diff view MUST show two versions of a value or record side by side or inline, marking additions, removals and changes by symbol as well as color. It is used for conflicts, undo previews and bulk-change previews. | M2 | UI |

## 9. Accessibility

Targets are the WCAG 2.2 level AA success criteria that apply to a native or canvas-rendered
application.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-120 | Every interactive control and every drawn region that conveys information MUST expose a role, a name that begins with its visible label, its state and its value. A test MUST walk the accessibility tree of every screen and fail on an unnamed or role-less node. | M0 | UI |
| UX-121 | Everything MUST be operable by keyboard in a logical order, with a visible focus indicator and no focus trap. Escape closes the topmost overlay and returns focus to what opened it. | M0 | UI |
| UX-122 | Contrast MUST meet UX-064 in both themes. | M0 | U |
| UX-123 | Color MUST NOT be the only way any information is conveyed: environment, status, data type, validation and differences also use text, icon or shape. | M0 | UI, R |
| UX-124 | Interface scale from 80% to 200% (UX-068) MUST NOT clip or overlap content or remove functionality. | M0 | UI |
| UX-125 | When the operating system or browser asks for reduced motion, transitions MUST be removed or reduced to a fade. No information is conveyed by motion alone. | M0 | UI |
| UX-126 | Pointer targets MUST be at least 24 by 24 points (44 by 44 on coarse pointers, UX-044). | M0 | UI |
| UX-127 | A change that happens away from the focus (results loaded, a job finished, an error) MUST be announced to assistive technology. | M2 | UI |
| UX-128 | Virtualized tables and trees MUST expose their total size and each visible item's position to assistive technology. | M2 | UI |
| UX-129 | Validation errors MUST be stated in text next to the field and associated with it. A placeholder is never the only label. | M0 | UI |
| UX-130 | The interface MUST NOT time out on the user, except for the security lock. Confirmations wait indefinitely. A toast that offers Undo stays at least ten seconds and the action remains available in the activity log afterwards. | M2 | UI |
| UX-131 | Before each minor release, a written screen-reader script covering the main journeys MUST be run on Windows and macOS and its result recorded. | M7 | M |
| UX-132 | If the web build cannot expose an accessibility tree to browser assistive technology (KC-086), its start screen MUST say so and point to the desktop app. | M0 | W, UI |
| UX-133 | An increased-contrast variant of each theme SHOULD be offered and SHOULD follow the operating system's contrast preference. | M7 | UI |

## 10. Keyboard

`Mod` is Ctrl on Windows and the web, Cmd on macOS. Browsers reserve some combinations; the web
build uses the alternatives shown.

| Action | Desktop | Web |
| --- | --- | --- |
| Command palette | `Mod+K` | `Mod+K` |
| Go to path | `Mod+P` | `Mod+P` |
| New tab | `Mod+T` | `Alt+T` |
| Close tab | `Mod+W` | `Alt+W` |
| Next / previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` | `Alt+]` / `Alt+[` |
| Go to tab 1…9 | `Mod+1`…`Mod+9` | `Alt+1`…`Alt+9` |
| Split pane | `Mod+\` | `Mod+\` |
| Toggle navigator / inspector | `Mod+B` / `Mod+I` | `Mod+B` / `Mod+I` |
| Run | `Mod+Enter` | `Mod+Enter` |
| Refresh the view | `Mod+R` | `Alt+R` |
| Find in view | `Mod+F` | `Mod+F` |
| New item | `Mod+N` | `Alt+N` |
| Edit / commit / cancel | `Enter` or `F2` / `Mod+S` or `Enter` / `Esc` | same |
| Delete selection (asks first) | `Delete` | `Delete` |
| Copy / copy as JSON | `Mod+C` / `Mod+Shift+C` | same |
| Zoom in / out / reset | `Mod+=` / `Mod+-` / `Mod+0` | same |
| Settings | `Mod+,` | `Mod+,` |
| Keyboard shortcut reference | `F1` | `F1` |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-140 | The shortcuts above MUST work as listed. Each is shown next to its action in menus and the command palette. | M2 | UI |
| UX-141 | A shortcut MUST NOT trigger a destructive action without the confirmation that the same action needs when invoked by pointer. | M2 | UI |
| UX-142 | The shortcut reference MUST list every shortcut for the current platform and be searchable. | M2 | UI |
| UX-143 | The user SHOULD be able to change shortcuts, with conflicts detected. | Later | UI |

## 11. Feedback, settings and first run

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| UX-160 | Every view MUST have designed loading, empty, partial and error states. An empty state says what belongs there and offers the action to begin. | M0 | UI |
| UX-161 | A result that is incomplete (a page of a larger set, a limit reached, a partial failure) MUST say so where the result is shown, with the numbers. | M2 | UI |
| UX-162 | A confirmation for a risky action MUST state the action, the target connection and its environment tag, and the number of items affected. Its confirm button names the action ("Delete 12 documents"), never "OK". The safe choice has initial focus. | M2 | UI |
| UX-163 | After a change to remote data, a toast MUST report what changed and offer Undo when the change is undoable. | M2 | UI |
| UX-164 | Settings MUST be one searchable screen with sections for Appearance, Behavior, Safety, Privacy, Data and About, and MUST show for each setting its default and a reset. | M0 | UI |
| UX-165 | First run MUST: follow the system theme; show the privacy statement (SEC-093) with the optional release check off; and lead to adding a first connection, with the emulator presented as the risk-free way to try the app. | M1 | UI |
| UX-166 | The About screen MUST show version, build hash, licenses of FireCraft and of every bundled third-party component, and the trademark notice (PRD-041). | M0 | UI |

## 12. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| UQ-1 | Can `eframe` expose an accessibility tree in the browser (KC-086)? This decides UX-132. | M0 |
| UQ-2 | How well does the toolkit shape complex scripts and right-to-left text (KC-087)? This bounds UX-066. | M2 |
| UQ-3 | Final palette values after the contrast test and a review on real displays. | M0 |
