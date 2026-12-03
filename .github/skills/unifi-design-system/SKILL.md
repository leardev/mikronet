---
applyTo: "**/*.{tsx,jsx,ts,css,scss}"
description: "UniFi Network design system — dark-first professional dashboard styling for network management applications. Use this skill when building UI components, pages, or styles for the Mikrotik Network Application."
---

# UniFi Network Design System Skill

> Apply this design system to ALL frontend components in the Mikrotik Network Application. Every component, page, and style must conform to these specifications.

## Visual Identity

**Mood:** Professional, data-dense, dark-first network operations center.
**Philosophy:** Information density is a feature. Color is reserved for status signals and primary actions. No decoration. Border-radius ≤ 8px. Transitions 100–150ms. Fixed left sidebar, persistent top bar, scrollable main content.

---

## Color Tokens (Dark Theme — Default)

```css
:root {
  /* Surfaces */
  --bg-base: #131416;
  --bg-elevated: #1c1e21;
  --bg-surface: #222427;
  --bg-hover: #2a2d31;
  --bg-active: #2f3237;
  --border-default: #2e3035;
  --border-subtle: #1e2023;

  /* Brand */
  --color-primary: #006fff;
  --color-primary-hover: #1a7fff;
  --color-primary-subtle: rgba(0,111,255,0.12);
  --color-blue-light: #4da6ff;

  /* Status */
  --color-success: #00b373;
  --color-success-subtle: rgba(0,179,115,0.12);
  --color-warning: #f5a623;
  --color-warning-subtle: rgba(245,166,35,0.12);
  --color-error: #f03d3d;
  --color-error-subtle: rgba(240,61,61,0.12);
  --color-info: #00b4d8;

  /* Text */
  --text-primary: #f0f1f2;
  --text-secondary: #9ea3ad;
  --text-tertiary: #6b7280;
  --text-inverse: #131416;
  --text-link: #006fff;

  /* Spacing */
  --space-1: 4px;
  --space-2: 8px;
  --space-3: 12px;
  --space-4: 16px;
  --space-5: 20px;
  --space-6: 24px;
  --space-8: 32px;
  --space-12: 48px;
}
```

## Color Tokens (Light Theme)

```css
[data-theme="light"] {
  --bg-base: #f4f5f6;
  --bg-elevated: #ffffff;
  --bg-surface: #f9fafb;
  --bg-hover: #f0f1f2;
  --border-default: #e3e5e8;
  --text-primary: #131416;
  --text-secondary: #6b7280;
  --text-tertiary: #9ea3ad;
}
```

## Device Status Colors

| Status | Color | Hex |
|---|---|---|
| Connected | Green | `#00b373` |
| Pending | Amber | `#f5a623` |
| Disconnected | Gray | `#6b7280` |
| Error | Red | `#f03d3d` |
| Updating | Blue | `#006fff` |

---

## Typography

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

### Application Shell Layout

```
Top Bar:    48px height, bg #1c1e21, border-bottom 1px #2e3035
Sidebar:    220px expanded / 56px collapsed, bg #0f1012, border-right 1px #2e3035
Content:    Scrollable, max-width 1440px centered, 12-column grid, 24px gutters
```

### Navigation Sidebar

```css
.nav-item {
  height: 36px;
  padding: 0 12px;
  border-radius: 6px;
  gap: 10px;
  font: 500 14px/36px var(--font-primary);
  color: var(--text-secondary); /* #9ea3ad */
}
.nav-item:hover { background: #2a2d31; color: #f0f1f2; }
.nav-item.active { background: #2f3237; color: #f0f1f2; border-left: 2px solid #006fff; }
```

Section labels: `10px / 600 / uppercase / letter-spacing: 0.08em / color: #6b7280`

### Cards

```css
.card {
  background: var(--bg-elevated); /* #1c1e21 */
  border: 1px solid var(--border-default); /* #2e3035 */
  border-radius: 8px;
  /* NO box-shadow on cards — borders only */
}
.card-header {
  padding: 16px 16px 12px;
  border-bottom: 1px solid var(--border-default);
  font: 600 14px/1.4 var(--font-primary);
}
.card-body { padding: 16px; }
```

### Buttons

**Primary:** `bg #006fff, color #fff, border-radius 6px, height 32px, padding 0 16px, font 500 14px`
- Hover: `#1a7fff` | Active: `#0055cc` | Disabled: `opacity 0.4`

**Secondary (Ghost):** `bg transparent, border 1px #2e3035, color #9ea3ad`
- Hover: `bg #2a2d31, color #f0f1f2`

**Danger:** `bg transparent, border 1px #f03d3d, color #f03d3d`
- Hover: `bg rgba(240,61,61,0.1)`

**Sizes:** Small: 28px/12px | Default: 32px/14px | Large: 40px/14px

### Form Inputs

```css
.input {
  background: #1c1e21;
  border: 1px solid #2e3035;
  border-radius: 6px;
  padding: 0 12px;
  height: 32px;
  font: 400 14px var(--font-primary);
  color: #f0f1f2;
}
.input:focus { border-color: #006fff; box-shadow: 0 0 0 2px rgba(0,111,255,0.2); outline: none; }
.input.error { border-color: #f03d3d; box-shadow: 0 0 0 2px rgba(240,61,61,0.15); }
```

Labels: `12px / 500 / #9ea3ad / margin-bottom 4px`

### Tables (Core Pattern)

```css
.table { background: #1c1e21; border: 1px solid #2e3035; border-radius: 8px; overflow: hidden; }
.table-header { height: 36px; font: 500 11px/36px uppercase; letter-spacing: 0.06em; color: #6b7280; padding: 0 16px; border-bottom: 1px solid #2e3035; }
.table-row { height: 40px; border-bottom: 1px solid #1e2023; padding: 0 16px; font: 400 14px; color: #f0f1f2; }
.table-row:hover { background: #2a2d31; }
.table-row.selected { background: #2f3237; border-left: 2px solid #006fff; }
.table-row:last-child { border-bottom: none; }
```

IP/MAC columns: monospace 12px #9ea3ad. Actions: icon buttons visible on row hover only.

### Client Table (UniFi Layout)

The client/device table follows the UniFi Network Application pattern: a dense, wide table where every row begins with a **status dot** and **device icon**, followed by the client name with a muted MAC suffix.

**Column order (matching UniFi):**

| # | Column | Content | Alignment |
|---|--------|---------|-----------|
| 1 | (dot + icon) | 8px status dot (green=online, gray=offline) + 16px device icon | center, 52px fixed |
| 2 | Name | `{displayName \|\| hostname} {mac_suffix}` — suffix is last 5 chars of MAC (e.g. "bc:22") in `--text-tertiary` | left |
| 3 | Vendor | MAC vendor or "—" in `--text-secondary`, 12px, truncated | left |
| 4 | Connection | Interface/AP name or Wired/WiFi indicator | left |
| 5 | WiFi | Technology + streams: "WiFi 4, 1x1", "WiFi 6, 2x2" or "—" | left |
| 6 | Experience | Signal quality: "Excellent" / "Good" / "Fair" / "Poor" or "—" | left |
| 7 | Channel | "1 (2.4 GHz, 40 MHz)" format or "—" | left |
| 8 | IP Address | Monospace, `--text-secondary` | left |
| 9 | Activity | Total bandwidth (bps) | right |
| 10 | Download | `↓` arrow + rate in **light-blue** `#4da6ff` | right |
| 11 | Upload | `↑` arrow + rate in **purple** `#a78bfa` | right |

**Status dot spec:**
```css
.statusDot {
  width: 8px; height: 8px; border-radius: 50%;
  flex-shrink: 0;
}
.statusDot.online  { background: #00b373; }
.statusDot.offline { background: #6b7280; }
```

**Experience badge colors:**
| Quality | Color | Condition |
|---------|-------|-----------|
| Excellent | `#00b373` (green) | signal > −50 dBm |
| Good | `#4da6ff` (blue) | signal > −65 dBm |
| Fair | `#f5a623` (amber) | signal > −75 dBm |
| Poor | `#f03d3d` (red) | signal ≤ −75 dBm |

**Name cell format:**
- Primary text: display name or hostname, 14px / 500 / `--text-primary`
- MAC suffix: last 5 chars of MAC address, 14px / 400 / `--text-tertiary`, inline after name with a space

**Channel cell format:**
- Derive band from channel: channels 1–14 → "2.4 GHz", 32–177 → "5 GHz", 1–7 (6 GHz) → "6 GHz"
- Format: `"{channel} ({band})"` — e.g. "1 (2.4 GHz)", "44 (5 GHz)"

### Status Badges

```css
.badge { display: inline-flex; align-items: center; border-radius: 4px; padding: 2px 8px; font: 500 11px uppercase; letter-spacing: 0.04em; gap: 4px; }
.badge.connected { background: rgba(0,179,115,0.12); color: #00b373; }
.badge.warning { background: rgba(245,166,35,0.12); color: #f5a623; }
.badge.error { background: rgba(240,61,61,0.12); color: #f03d3d; }
.badge.updating { background: rgba(0,180,216,0.12); color: #00b4d8; }
```

### Stat Widgets

Value: `28px / 600 / #f0f1f2 / tabular-nums`
Label: `11px / 500 / uppercase / 0.06em / #6b7280 / margin-top 4px`
Trend: Up `#00b373 ↑` | Down `#f03d3d ↓` | Neutral `#6b7280`

### Modals

Overlay: `rgba(0,0,0,0.6)`. Modal: `bg #1c1e21, border 1px #2e3035, border-radius 8px, max-width 480px, shadow 0 20px 60px rgba(0,0,0,0.5)`

### Toasts

Same surface as modals: `--bg-elevated, border 1px --border-default, --radius-lg, --shadow-overlay`. Status color on the icon only, no colored edge. Bottom-right stack, newest at the bottom; on mobile full width above the bottom bar. Actions use the small secondary `Button`.

### Tabs

`border-bottom 1px #2e3035, items: 14px/500 #9ea3ad, active: #f0f1f2 + border-bottom 2px #006fff`

---

## Elevation Levels

| Level | Usage | Style |
|---|---|---|
| 0 | App background | `#131416` |
| 1 | Cards, panels | `#1c1e21 + border` |
| 2 | Dropdowns | `#1c1e21 + shadow 0 8px 24px rgba(0,0,0,0.4)` |
| 3 | Modals | `#1c1e21 + shadow 0 20px 60px rgba(0,0,0,0.5)` |
| 4 | Toasts | Same surface as modals (`--bg-elevated` + `--shadow-overlay`) |

## Icons

- Sizes: 16px (nav/tables), 20px (card headers), 24px (empty states)
- Style: line icons, 1.5px strokes, rounded caps
- Library: **Lucide React** (`lucide-react`)
- Device icons: muted gray `#6b7280` silhouettes

## Responsive Breakpoints

| Breakpoint | Width | Sidebar |
|---|---|---|
| Desktop | ≥ 1280px | Full 220px |
| Laptop | 1024–1279px | Collapsed 56px |
| Tablet | 768–1023px | Hidden (hamburger) |
| Mobile | < 768px | Simplified view |

## Do's and Don'ts

**DO:** Dark surfaces by default. Reserve blue for primary actions. Monospace for IPs/MACs. Uppercase column headers. `tabular-nums` on all numbers. 100–150ms transitions. Border-radius ≤ 8px. Status dots paired with labels.

**DON'T:** No gradients. No shadows on cards (use borders). No font-weight > 600. No border-radius > 8px on panels. No decorative elements. No color for decoration. No center-aligned body/table text. No more than 2 font sizes per component.
