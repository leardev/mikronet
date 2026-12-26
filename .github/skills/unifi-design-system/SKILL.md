---
name: unifi-design-system
applyTo: "**/*.{tsx,jsx,ts,css,scss}"
description: "UniFi Network design system — dark-first professional dashboard styling for network management applications. Use this skill when building UI components, pages, or styles for the Mikrotik Network Application."
---

# UniFi Network Design System Skill

> Apply this design system to ALL frontend components in the Mikrotik Network Application. Every component, page, and style must conform to these specifications.

## Visual Identity

**Mood:** Professional, data-dense, dark-first network operations center.
**Philosophy:** Information density is a feature. Color is reserved for status signals and primary actions. Restrained decoration. Radius from the `--radius-*` tokens. Transitions 100–150ms. Fixed left sidebar, persistent top bar, scrollable main content.

---

## Tokens

`frontend/src/index.css` is the authority for values, in both themes. Use the variables, never copied
hex values: surfaces `--bg-*`, borders `--border-*`, brand `--color-primary*`, status
`--color-success|warning|error|info` (plus `-subtle`), traffic `--color-download|upload`, text
`--text-*`, `--space-*`, `--radius-sm|md|lg|xl`, `--shadow-card|raised|overlay`, `--card-sheen`,
`--font-primary|mono`.

## Status Colors

Online/success green, warning/pending amber, offline/error red, updating/info blue, unknown muted.
Use `StatusBadge`, always with text or an icon.

---

## Typography

Where a shared component's CSS module differs from this table (for example `PageHeader`, `StatCard`), the
module wins.

**Primary Font:** `"Inter", system-ui, -apple-system, sans-serif`
**Monospace:** `"JetBrains Mono", "SF Mono", Consolas, monospace`

| Role | Size | Weight | Line Height | Letter Spacing |
|---|---|---|---|---|
| Page Title | 20px | 600 | 1.3 | -0.01em |
| Section Header | 16px | 600 | 1.4 | -0.01em |
| Card Title | 14px | 600 | 1.4 | -0.01em |
| Body | 14px | 400 | 1.5 | 0 |
| Body Small | 12px | 400 | 1.5 | 0 |
| Label | 12px | 500 | 1.4 | 0 |
| Caption | 11px | 400 | 1.4 | 0 |
| Column Header | 11px | 500 | 1.4 | 0.06em (uppercase) |
| Monospace | 12px | 400 | 1.6 | 0 |
| Stat Value | 28px | 600 | 1.2 | 0 |
| Stat Label | 11px | 500 | 1.3 | 0.06em (uppercase) |

**Rules:**
- `font-variant-numeric: tabular-nums` on ALL numbers
- Uppercase ONLY for column headers and section labels — never body text
- IP addresses, MAC addresses, ports → monospace font always
- Max font weight: 600

---

## Component Specifications

Use the components in `frontend/src/components/` (`ui.tsx` for primitives) and match sibling pages;
their CSS modules are the specification.

- **Shell:** `--sidebar-width`, `--topbar-height`; on mobile a bottom bar (`--bottom-nav-height`).
- **Cards, stat tiles, modals:** `--radius-lg`, `--border-default`, cards with `--card-sheen` and `--shadow-card`.
- **Buttons and inputs:** `Button`, `IconButton`, `Input`, `Select`; visible focus ring.
- **Tables:** all look the same, from `.data-table` in `index.css`: 30px uppercase headers without a
  background, 34px rows, 13px text. A page's `.table` starts with `composes: data-table from global` and adds
  only its own layout (never header, padding, font or hover styles); the selected row composes `row-selected`.
  A status dot, severity or expand icon leads the first cell instead of taking a column without a header.
  Monospace IPs/MACs, `SortableHeader`, an `Actions` label on the header of row buttons.

### Toasts

Same surface as modals: `--bg-elevated, border 1px --border-default, --radius-lg, --shadow-overlay`. Status color on the icon only, no colored edge. Bottom-right stack, newest at the bottom; on mobile full width above the bottom bar. Actions use the small secondary `Button`.

### Tabs

Use `Tabs` from `components/ui.tsx`.

---

## Elevation

Borders first; `--shadow-card` for cards, `--shadow-raised` for raised controls, `--shadow-overlay` for
modals, menus and toasts.

## Icons

`@mdi/js` paths rendered with `MdiIcon`. 16px in navigation and tables, 20px in headers, 24px in empty states.

## Responsive

Mobile layout: `MOBILE_QUERY` in `hooks/useIsMobile.ts` (narrow screens and phones held sideways).

## Do's and Don'ts

**DO:** Dark surfaces by default. Reserve blue for primary actions. Monospace for IPs/MACs.
`tabular-nums` on numbers. 100–150ms transitions. Status colour paired with a label.

**DON'T:** No new gradients or decoration beyond the tokens. No font-weight > 600. No color for
decoration. No center-aligned body or table text.
