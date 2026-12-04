---
name: ux-writing-a11y
description: "UI copy and accessibility rules with examples — labels, errors, empty states, confirmations, keyboard, focus, contrast. Use when writing user-visible text (including API error messages) or building controls, dialogs and forms."
---

# UX writing and accessibility

## Copy
Sentence case, short, no "please", no "successfully", the same noun as the rest of the app.

| Kind | Pattern | Example |
| --- | --- | --- |
| Button | verb + object | "Add device", not "Submit" or "OK" |
| Error | what failed + what to do | "Couldn't reach the router. Check the host and API port." |
| Empty | what's missing + when it appears | "No clients. They appear once devices are polled." |
| Confirm | consequence, verb on the button | "Delete device? Its history is removed." / "Delete device" |
| Success toast | past tense | "Device added" |

- Never show a raw error object, status code or internal name on its own.
- Units on every number; say which time range a total covers.

## Accessibility
- `<button>` for actions, links for navigation; no clickable `div`.
- Every input has a visible label (`Input`, `Select` take `label`); icon-only buttons get an `aria-label`.
- Field errors go next to the field (`error` prop on `Input` and `Textarea`); keep what the user typed.
- Everything works by keyboard with a visible focus ring. `Modal` moves, traps and restores focus;
  `FullScreenSheet` and `BottomSheet` only close on Escape, so handle focus yourself where it matters.
- Status is never colour alone; text contrast at least 4.5:1 in dark and light themes.
- Touch targets at least 44 px; nothing reachable only by hover.
- Respect `prefers-reduced-motion` (`usePrefersReducedMotion`).
- Announce async results that matter (`role="alert"` for errors, as `Notice` does).
- Tests find controls by role and name (`getByRole`); if that is hard, fix the markup.
