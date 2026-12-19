# 015 · Dashboards

| | |
| --- | --- |
| Status | Outline |
| Version | 0.2 |
| Last updated | 2026-12-19 |

## 1. Purpose

A dashboard is a page the user composes from widgets that each show something from one of their
connections: a list of documents, a number, a chart, a map of points, a count of users, a file.
Dashboards let a person keep the few figures they check every day in one place, refreshed on a
schedule they choose, with the cost of each refresh in plain view.

This document also defines the **chart component** that every chart in FireCraft uses: charts of
query results (spec 007, Firestore analysis), dashboard charts, and charts the assistant suggests
(spec 016).

## 2. Scope

| Milestone | Delivers |
| --- | --- |
| M8 | The chart component, its export, and its accessibility (section 7). It arrives with charts of query results |
| M11 | Dashboards, every widget type, inputs, refresh and cost (sections 3 to 6, 8) |

Out of scope: dashboards that run when the app is closed, alerts sent anywhere, and shared live
dashboards. There is no FireCraft server to run or share them (PRD-004).

A dashboard is a **definition** saved on the device. It holds what to show and how, never the data
shown: results live in memory while the dashboard is open (SEC-091).

## 3. Dashboards

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| DSH-001 | A dashboard MUST be a named definition saved in the local store: its widgets, their layout, their sources and their refresh settings. It MUST NOT contain query results or other remote data; the only remote values it may hold are literal values in widget queries and notes the user typed. | M11 | U, R |
| DSH-002 | The user MUST be able to create, rename, duplicate, reorder and delete dashboards (deletion asks first), and to keep any number of them. A dashboard opens as a tab of its own type (UX-306). | M11 | UI |
| DSH-003 | Widgets MUST be placed and resized freely on a grid, by pointer and by keyboard. The layout MUST adapt to the width classes of spec 006 without being lost: in Compact the widgets stack in one column in their reading order (UX-040, UX-041). | M11 | UI |
| DSH-004 | Each widget MUST be bound to one connection and, where it applies, one database, instance or bucket, and MUST show that connection's environment tag (UX-004). One dashboard MAY mix connections. | M11 | UI |
| DSH-005 | The user MUST be able to clone a widget within its dashboard or into another dashboard, and to change the clone's connection. | M11 | UI |
| DSH-006 | A dashboard restored at start, or opened from a saved workspace or a link, MUST NOT issue any remote request until the user opens it and chooses to load it (UX-024). | M11 | E |

## 4. Widgets

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| DSH-020 | A **list** widget MUST show the documents of a collection, a saved query or a query defined in the widget, with a limit (default 10) and the fields the user picks. A row opens the document in a tab or a peek (UX-312). | M11 | C, UI |
| DSH-021 | A **document** widget MUST show chosen fields of one document, or the whole document as a tree. | M11 | C, UI |
| DSH-022 | An **aggregation** widget MUST show a count, sum or average over a query, computed by the server's aggregation (KC-030, KC-193), and MAY compare it with an earlier period: the user names a timestamp field and a period, and the widget runs the same aggregation over the current and the previous period and shows both values and the change as a number and a percentage. | M11 | C, UI |
| DSH-023 | A **chart** widget MUST draw a query's or aggregation's results with the chart component (section 7), in any of its chart types. | M11 | UI |
| DSH-024 | A **top list** widget MUST show the most frequent values of a field, or the values with the largest sum of another field, with their counts or sums. Where the database offers grouped aggregation (pipeline queries on Enterprise edition, KC-041) it MUST use it; otherwise it computes over a bounded query and states "top values among N documents read". | M11 | C, UI |
| DSH-025 | A **map** widget MUST plot points taken from a GeoPoint field, a pair of latitude and longitude fields, a geohash string field, or a two-number array field, with the map view of UX-220, on its outline map drawn from bundled public-domain data. It MUST NOT fetch map tiles or anything else (SEC-031). Selecting a point shows its document in a peek. | M11 | U, UI |
| DSH-026 | A **notes** widget MUST hold text the user writes, rendered as inert text with headings, lists and emphasis only. Links in it open only under SEC-032. | M11 | UI |
| DSH-027 | A **user count** widget MUST show the number of Authentication users of a project or tenant, with the time it was taken. It MUST count with the count-only form of `accounts:query` (KC-150) and state how many requests one refresh costs; if that form proves unavailable, it pages through the user list (KC-050) and says so. | M11 | C, UI |
| DSH-028 | A **Cloud Storage** widget MUST show either one file, previewed as spec 009 allows, or the listing of a folder with its object count and the total size of the objects listed. | M11 | C, UI |
| DSH-029 | A **Realtime Database node** widget MUST show a node's value, or its children as a list with a limit, reading with `shallow` or a limited query so that a refresh never downloads more than the widget shows (KC-060). | M11 | C, UI |
| DSH-030 | **Realtime Database aggregation, chart and top-list** widgets MUST compute a count, sum or average of a child field over the children of a node, up to a limit the user sets (default 1,000, at most 10,000), with the period comparison of DSH-022 by a child timestamp field. Because the computation runs on the device, the widget MUST state how many children and bytes each refresh reads. | M11 | C, UI |
| DSH-031 | A **bookmarks** widget MUST list chosen bookmarks (UX-327) and open them. | M11 | UI |

## 5. Inputs

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| DSH-040 | An **input** widget MUST hold a named, typed value (text, number, boolean, timestamp, date range, or a choice from a list) that other widgets of the dashboard use as a parameter of their queries, with the same parameter mechanism as saved queries (FS-057). Changing the value re-runs the widgets that use it once the user stops typing. | M11 | U, UI |
| DSH-041 | A widget MUST show which inputs it uses. While a required input is empty, the widget MUST show a prompt for it and MUST NOT run its query without the condition. | M11 | UI |

## 6. Refresh and cost

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| DSH-050 | Each widget MUST refresh manually, at an interval the user chooses (30 seconds, 1, 5, 15 or 60 minutes, or daily), or live where the service offers live updates (Realtime Database streaming, KC-062; Firestore live updates where spec 007 provides them, polling on the web per KC-032). The dashboard MUST offer **Refresh all**, and each widget shows when it last refreshed. | M11 | UI |
| DSH-051 | Before an interval or live refresh is turned on, the widget MUST show the estimated cost of one refresh and of one hour, in the service's billing units (reads, bytes downloaded, requests). Every refresh MUST be counted by the session cost meter (PRD-016), which can show the dashboard's share. | M11 | U, UI |
| DSH-052 | A widget whose single refresh is estimated above the confirmation threshold of PRD-015 MUST refresh only when the user asks, and MUST ask each time. | M11 | U, UI |
| DSH-053 | Interval and live refreshes MUST pause while the dashboard is not visible (another tab, a hidden or minimized window, a background browser tab) and while the app is offline, and MUST show that they are paused. No dashboard refreshes while it is closed. | M11 | U, UI |
| DSH-054 | Widgets MUST only read. A widget's request MUST be a `read` command, and editing an item shown in a widget happens in a tab, under the safety policy. | M11 | U |
| DSH-055 | A widget's failure MUST be shown in that widget with its error category and next step (ARC-050), and MUST NOT stop the other widgets. | M11 | UI |

## 7. The chart component

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| DSH-060 | FireCraft MUST have one chart component in the `ui` crate, used by charts of query results, dashboard widgets and assistant suggestions. It MUST draw bar, line, area, pie, donut, scatter and histogram charts and a single-number display, with axes, a legend and a tooltip, drawn by FireCraft itself with no web content. | M8 | UI |
| DSH-061 | A chart MUST map a field to each axis or slice, aggregate (count, sum, average, minimum, maximum) and bucket time values on the device, and state how many rows it covers and whether more exist (PRD-014). | M8 | U, UI |
| DSH-062 | A chart whose source updates live MUST redraw as the data changes, at most a few times a second, without losing the user's zoom or selection. | M8 | UI |
| DSH-063 | The user MUST be able to export a chart as a PNG or SVG file, copy it to the clipboard as an image where the platform allows (KC-199), and export or copy its data as CSV or JSON. Export is rendered on the device with the embedded fonts. | M8 | U, UI |
| DSH-064 | Series colors MUST come from a categorical token group that reaches 3:1 against the chart surface in every theme (UX-064), and series MUST also differ by marker or pattern (UX-123). | M8 | U |
| DSH-065 | Every chart MUST expose its type, title and a summary to assistive technology, and MUST offer its data as a table (UX-120, UX-128). | M8 | UI |

## 8. Sharing and storage

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| DSH-070 | Dashboards MUST be exportable and importable in a FireCraft file (UX-340 to UX-342) and in the settings export (LOC-045), as definitions only. | M11 | U |
| DSH-071 | Dashboards MUST be kept in their own record family in the local store, listed in Settings → Data (LOC-002) and cleared with it. | M11 | U |

## 9. Commands

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| DSH-080 | The commands below MUST be registered (ARC-030). A widget refresh invokes the service's own read commands (for example `firestore.documents.query` and the aggregation command of spec 007); `dashboards.refresh` only orchestrates them. | M11 | U |

| Command | Effect | Runs as | Confirm |
| --- | --- | --- | --- |
| `dashboards.list` / `dashboards.get` | local | call | none |
| `dashboards.save` | local | call | none |
| `dashboards.delete` | local | call | required |
| `dashboards.refresh` | read | call | none |
| `charts.export` | local | call | none |

## 10. Platform differences

| Capability | Desktop | Web | Cause |
| --- | --- | --- | --- |
| Copy a chart as an image | Yes | Where the browser's clipboard accepts images (KC-199) | Browser API support differs |
| Live Firestore widgets | As spec 007 provides | Polling | No documented browser transport (KC-032) |
| Refresh in background windows | Paused (DSH-053) | Paused; browsers also slow background tabs | Same rule; browser scheduling |

## 11. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| DQ-1 | How is a top list computed on Standard edition without reading many documents? Options: a bounded query (as drafted), or counting one aggregation per known value. | M11 |
| DQ-2 | Which outline data serves the map, at what detail, within the web size budget of ARC-065? Shared with the map view of UX-220 (KC-128). | M8 |
| DQ-3 | Should the period comparison of DSH-022 support calendar periods (this month against last month) as well as rolling ones? | M11 |
| DQ-4 | Does the count-only `accounts:query` of KC-150 count every account of a project or tenant, so that DSH-027 never has to page through the users? | M11 |
