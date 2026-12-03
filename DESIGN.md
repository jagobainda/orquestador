# Design

This file is the single source of the visual and interaction design of Orquestador Desktop. It applies to the web UI and to the Tauri window, which load the same frontend. Change it together with `web/src/styles/theme.css` and never let them disagree.

## Identity

- Dark theme only, modelled on the Claude desktop and web apps: a neutral dark gray surface, light text and Claude orange accents.
- Soft dark neumorphism: one material for every level, depth expressed with paired shadows instead of borders or different background colors.
- No Anthropic or Claude logos anywhere, including the app icon. The icon is an abstract node graph: an ink center joined to three orange nodes.
- Calm and dense enough for long sessions: flat text, roomy gutters, color reserved for state.

## Tokens

`web/src/styles/theme.css` owns the single Tailwind CSS 4 `@theme`, loaded from `web/src/main.css` and integrated in Vite with `@tailwindcss/vite`. It resets Tailwind's default palette with `--color-*: initial`, stores each literal below once and references those variables from the shadow utilities and the typography bridge.

| Token | Value | Use |
| --- | --- | --- |
| `--color-surface` | `#1F1F1F` | Claude dark gray material for the page, cards, controls and transcripts |
| `--color-ink` | `#EDEDED` | Main text, tool text and strong iconography |
| `--color-muted` | `#A8A8A8` | Secondary labels, metadata and meaningful control outlines |
| `--color-accent-strong` | `#D97757` | Claude orange: status text, links, focus, active controls and meaningful status marks |
| `--color-accent` | `#C6613F` | Deep orange for supplemental decorative status fills |
| `--color-shade` | `#111111` | Lower-right shadow |
| `--color-highlight` | `#2D2D2D` | Upper-left highlight |
| `--shadow-raised` | `10px 10px 22px var(--color-shade), -10px -10px 22px var(--color-highlight)` | Structural cards |
| `--shadow-control` | `5px 5px 11px var(--color-shade), -5px -5px 11px var(--color-highlight)` | Raised controls and rows |
| `--inset-shadow-sunken` | `inset 6px 6px 12px var(--color-shade), inset -6px -6px 12px var(--color-highlight)` | Transcripts, fields, toggle tracks and pressed state |
| `--inset-shadow-control` | `inset 3px 3px 7px var(--color-shade), inset -3px -3px 7px var(--color-highlight)` | Chips, empty checkboxes, segments and selected rows |
| `--radius-card` / `--radius-control` | `2.25rem` / `1.25rem` | Large card / control; switches use full rounding |
| `--font-sans` | `"Segoe UI", system-ui, sans-serif` | Local UI font, 15–16 px body text |
| `--font-mono` | `Consolas, ui-monospace, monospace` | Technical blocks, paths and commands |
| `--ease-control` | `ease-out` | 180 ms shadow transitions |

`theme.css` also sets `color-scheme: dark` on `:root` so scrollbars, file pickers and other native controls match the theme.

## Color rules

- Every level uses `bg-surface`. Never introduce another background color or a raw hex, `rgb()` or named color in a component.
- Text is `text-ink`; secondary text is `text-muted`.
- Orange means state or interaction: status text, links, focus rings, the active side of a switch, the selected row ring and alerts (`text-accent-strong`). Do not use orange for decoration or large fills.
- `accent` (deep orange) is only a supplemental fill, such as a status dot, and always sits next to a legible state label or another high-contrast cue. Color is never the only carrier of meaning.
- Links use an explicit foreground color and an underline.

## Contrast

Contrast follows WCAG 2.x relative luminance (sRGB linearization breakpoint 0.04045, ratio `(Llighter + .05)/(Ldarker + .05)`), measured on `--color-surface`.

| Foreground | Ratio | Allowed use |
| --- | --- | --- |
| Ink | 14.08:1 | Normal text |
| Muted | 6.93:1 | Normal text, control outline |
| Claude orange (`accent-strong`) | 5.28:1 | Normal text and non-text controls |
| Deep orange (`accent`) | 4.07:1 | Supplemental decoration with a separate state cue |
| Shade | 1.15:1 | Decorative shadow only |

Normal text needs 4.5:1 and meaningful controls 3:1. Under `@media (prefers-contrast: more)`, `theme.css` redefines `--color-shade` as `#000000` so every shadow deepens, and controls add a 1 px `--color-muted` border with Tailwind's `contrast-more:` variant. Native checkboxes and radios use a 1 px `--color-muted` outline instead, because Chromium ignores borders on native-appearance inputs.

## Depth

- Structural cards: `rounded-card bg-surface p-6 shadow-raised`.
- Buttons and rows: `rounded-control shadow-control`; pressed state switches to `inset-shadow-control` and drops the outer shadow.
- Fields, transcripts and toggle tracks are sunken: `inset-shadow-sunken`. Keep text away from the darkened inset edges with generous padding.
- Selected items combine `inset-shadow-control` with a 2 px `ring-accent-strong`.
- The shadow itself is decorative; a control boundary must remain visible without it under `contrast-more:`.

## Layout

- A fixed left sidebar (`aside`, card material, `w-80`, 2rem gutters) holds the app name, the connection status, the section navigation and the project picker with its recent projects.
- Section navigation is a `nav` labelled «Secciones» with one link per section. The current link has `aria-current="page"`, `font-semibold`, `inset-shadow-control` and a 2 px `ring-accent-strong`; the others are flat and raise with `shadow-control` on hover. The URL fragment (`#conversacion`, `#proveedores`, `#historico`, `#datos`) keeps the section across reloads; any other fragment opens the conversation.
- Sections that are not shown stay mounted with the `hidden` attribute, so the live run, drafts and scroll positions survive navigation.
- The conversation view places the chat and the worker panel side by side from `lg` (3fr/2fr), each card scrolling internally, with the chat log filling the remaining height and the composer at the bottom. Below `lg` they stack and the log caps at 60vh. Other sections are capped at `max-w-5xl`.

## Typography and spacing

- System fonts only, no network fonts or assets.
- Body 15–16 px; section titles `text-lg font-semibold`; the page title `text-2xl font-semibold`; secondary lines `text-sm text-muted`.
- Technical content (paths, commands, tool input) uses `font-mono`.
- Layout uses flex columns with `gap-3` to `gap-8` and `p-6` to `p-10`; avoid dense borders and dividers, except `border-shade` between table rows.

## Interaction and accessibility

- Focus: a 2 px `accent-strong` outline with a 4 px offset on `:focus-visible`, applied through the shared `focusRing` class.
- Keyboard access for every action. The worker tree follows the ARIA tree pattern (`tree`/`treeitem`, arrows, Home/End).
- Switches show a text label and a visible state (`Activado`/`Desactivado`), not only position or color.
- Motion: 180 ms `ease-control` shadow transitions, disabled with `motion-reduce:`.
- Native form controls use `accent-accent-strong`.
- WCAG 2.x AA is the floor: contrast, focus visibility, names and roles.

## Shared component classes

`web/src/features/chat/ui.ts` exports the shared class strings. Reuse them instead of redefining equivalents:

| Export | Purpose |
| --- | --- |
| `focusRing` | Visible keyboard focus |
| `cardClass` | Structural card |
| `buttonClass` | Raised button with pressed, disabled and high-contrast states |
| `fieldClass` | Sunken text field |
| `choiceClass` | Checkbox and radio |
| `alertClass` | Status or error text in orange |
| `rowClass` | Raised list row or message bubble |
| `noticeClass` | Sunken notice or confirmation panel |
| `logClass` | Scrollable sunken log; each use sets its own height, such as the conversation or a worker transcript |

## Content

- All visible text is Spanish; identifiers and code are English.
- Every panel has an explicit empty state.
- The user talks only to the orchestrator. Worker panels are read-only and must not contain text inputs or action buttons.
- Markdown is rendered safely with `react-markdown`: raw HTML is ignored, images are not shown and only absolute `http(s)` links are kept. Markdown colors come from the `prose-orq` bridge in `theme.css`, because `@tailwindcss/typography` variables are internal to the plugin.

## Provider markers

A provider may declare a decorative marker color. The server validates it, React sets it as the `--provider-color` custom property through the CSSOM `style` object, and the marker uses `bg-(--provider-color)`. The served HTML never contains an inline `style` attribute, so the page stays within the CSP `style-src 'self'`. The provider name is always shown as text next to the marker.

## Tailwind rules

- One `@theme`, in `web/src/styles/theme.css`. Components use semantic utilities generated from it.
- Custom CSS is limited to the `prose-orq` typography bridge, the `prefers-contrast: more` shade override, `color-scheme: dark` and the validated provider marker.
- No CSS modules, no inline style attributes and no arbitrary color values.

## Verification

Phase 6 checks keyboard focus, 4.5:1 normal text and 3:1 meaningful controls, the `contrast-more` variant and fixed-viewport screenshots of every main view in the browser and in WebView2.
