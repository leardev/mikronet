---
name: ux-design
description: "Design a screen or interaction before coding it — user task, layout, states, and which existing component or hook to use. Use when adding or changing anything a user sees (ux-review judges it afterwards)."
---

# UX design: decide before coding

Visual tokens: `unifi-design-system`. Review criteria: `ux-review`.

## 1. Answer first (a few lines, in your plan)
- What question is the admin asking here, and what do they do next?
- What is the one most important value? It goes first and largest.
- Where does it live? Extend an existing page or panel before adding a new one.
- At 412 px wide: what stays, what moves into a sheet?

## 2. Pick the pattern
| Situation | Use |
| --- | --- |
| Key figures | `StatCard` (with `to` linking to the source), `LiveNumber` |
| List on desktop / mobile | table + `SortableHeader`, `ColumnPicker`, `useResizableColumns` / `MobileList`, `MobileSortBar`, `MobileFilters` |
| Inspect one item | `DetailPanel` or `FullScreenSheet`, selection via `useDetailSelection` |
| Short mobile choice | `BottomSheet` |
| Switch views / few options | `Tabs` / `SegmentedControl`; many options: `Select`, `FilterCombobox` |
| Filter | `SearchInput`, `FilterChip` |
| Time range | `TimeRangeSelector`, `useTimeRange` |
| On/off, number | `Toggle`, `NumberStepper` |
| Status | `StatusBadge` (colour plus text or icon) |
| Inline problem / action result | `Notice` / `useToast` |
| Reversible action | do it, then toast with an `Undo` action |
| Irreversible action | `Modal` naming the object and the consequence |
| Loading / empty | `SkeletonTable`, `SkeletonStatRow`, `SkeletonChart` / `EmptyState` |
| Header actions | `PageHeader`, `HeaderActions`, `RefreshButton`, `ExportButton` |

Primitives are in `components/ui.tsx`; the rest in `components/` and `hooks/`.

## 3. Design every state
Loading, empty (why, and the next step), error (what failed, retry), partial or stale, populated,
extreme (10,000 rows, long hostname, IPv6, null), viewer role, live update while the user is reading.

## 4. Interaction rules
- Tabs, filters, range and selection live in the URL (`useUrlState`); Back closes a sheet.
- Skeletons match the final layout; live data never moves what the pointer is on.
- Defaults cover the common case; advanced options are one click away.
- Don't make users retype or remember: keep their input after an error, offer copy for MACs and IPs.
- Disable a button while its request runs.
