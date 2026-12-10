---
name: ux-review
description: "UX review heuristics and the established UI patterns of this repository's dashboard — information design for network data, states (loading/empty/error/live), responsive and mobile rules, accessibility, and UX copy. Use with the unifi-design-system skill when designing, building or reviewing anything a user sees."
---

# UX review guide

The `unifi-design-system` skill defines the visual language (tokens, type, components, breakpoints).
This skill covers how screens should behave and how to judge them.

## Users and context

Home-lab and small-office network admins checking health at a glance, and drilling into a device,
client, application or incident when something looks wrong. Sessions are short and frequent, often on
a phone (installed as a PWA, also on iOS). Dense information is welcome; ambiguity is not.

## Established patterns — new UI must reuse them

Look at existing pages before inventing anything (`frontend/src/pages`, `frontend/src/components`):
- **Tables**: resizable columns (`useResizableColumns`), sortable headers, row click opens a detail
  panel/page, search + **filter chips** that show included vs excluded values, export buttons.
- **URL state** (`useUrlState`): tabs, filters, time range and selected item live in the URL.
- **Live data**: values update over the live-events stream; users can **pause** live updates (`useLivePaused`, `LivePauseButton`);
  updates must not shift layout or steal focus/scroll position.
- **Undo** for reversible destructive actions; confirmation only for irreversible ones.
- **Toasts** (`useToast`) for results of actions; inline messages for form validation.
- **Mobile**: tabs swipeable, detail views full-screen, bottom-safe-area aware, no horizontal page scroll.
- **Roles**: viewers see data but not admin actions (hidden or disabled with a reason).

## Heuristics

1. **States** — every data view has loading (skeleton, not a spinner jumping the layout), empty
   (says why and what to do), error (what failed, retry), partial (some sources failed, e.g. UniFi
   down) and populated states.
2. **Numbers** — unit always shown; use `formatBytes`, `formatBitsPerSec`, `formatDuration`,
   `formatLatency`, `formatPercent`, `formatRelative` from `src/utils.ts`; consistent precision;
   tabular numerals in tables; time ranges labelled; absolute time available on hover for relative
   times.
3. **Status** — colour + icon/text (never colour alone); the same status uses the same colour and word
   everywhere (online/offline/updating, severity levels).
4. **Hierarchy** — the answer to "is something wrong?" is visible first; secondary detail is one click
   away, not crammed in.
5. **Long and odd data** — long hostnames/domains, IPv6 addresses, MACs, zero, null, thousands of rows:
   truncate with ellipsis keeping the distinguishing part, full value on hover/copy, virtualise or
   paginate big lists.
6. **Feedback and safety** — immediate response to every action, disabled state while saving, no
   double submits, destructive actions undoable or confirmed, unsaved form changes not silently lost.
7. **Consistency** — same component and wording for the same concept across pages; check siblings.
8. **Accessibility** — semantic HTML (buttons are `<button>`, tables are `<table>`), labels for inputs
   and icon-only buttons (`aria-label`), visible focus ring, full keyboard use, dialogs trap and
   restore focus, contrast ≥ 4.5:1 for text (3:1 for large text and UI parts) in **both** themes,
   `prefers-reduced-motion` respected (globe/map animations, transitions).
9. **Responsive** — check 412×915 (mobile project in e2e) and 1920×1080; also ~768 and ~1280; touch
   targets ≥ 44×44 px; no hover-only affordances on touch.
10. **Copy** — sentence case, short, specific; errors say what happened and what to do; terminology
    matches the rest of the app (Devices, Clients, Applications, Problems; security Incidents …); no internal jargon or
    raw error codes without explanation.

## Severity guide

- BLOCKER: task impossible, data loss, unreadable in a theme, broken mobile layout.
- MAJOR: missing state, design-system violation, inaccessible control, misleading numbers or units.
- MINOR: inconsistency or polish. NIT: taste.
