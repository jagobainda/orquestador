# Design tokens

`web/src/styles/theme.css` owns the single Tailwind CSS 4 `@theme`. Load it from the Tailwind entry CSS and use `@tailwindcss/vite` in Vite. Reset Tailwind's default palette with `--color-*: initial`. Store the following literals once and reference those variables from the shadow utilities and the typography bridge.

| Token | Value | Use |
| --- | --- | --- |
| `--color-surface` | `#F0EEE6` | Cream material and transcript background |
| `--color-ink` | `#141413` | Main text, tool text and strong iconography |
| `--color-muted` | `#524D43` | Secondary labels and meaningful control outlines |
| `--color-accent` | `#D97757` | Supplemental decorative status fill |
| `--color-accent-strong` | `#A9522F` | Status text, links, focus and meaningful status marks |
| `--color-shade` | `#CBC7BA` | Warm lower-right shadow |
| `--color-highlight` | `#FFFFFF` | Upper-left highlight |
| `--shadow-raised` | `10px 10px 22px var(--color-shade), -10px -10px 22px var(--color-highlight)` | Structural cards |
| `--shadow-control` | `5px 5px 11px var(--color-shade), -5px -5px 11px var(--color-highlight)` | Raised controls and rows |
| `--inset-shadow-sunken` | `inset 6px 6px 12px var(--color-shade), inset -6px -6px 12px var(--color-highlight)` | Transcript, fields, toggle track and pressed state |
| `--inset-shadow-control` | `inset 3px 3px 7px var(--color-shade), inset -3px -3px 7px var(--color-highlight)` | Chips, empty checkboxes and segments |
| `--radius-card` / `--radius-control` | `2.25rem` / `1.25rem` | Large card / control, use full rounding for switches |
| `--font-sans` | `"Segoe UI", system-ui, sans-serif` | Local UI fonts, 15–16 px body text |
| `--font-mono` | `Consolas, ui-monospace, monospace` | Technical blocks |
| `--ease-control` | `ease-out` | 180 ms shadow transitions with reduced-motion variants |

Use the same surface on each level. Keep text flat and use roomy gutters. Normal transcript text uses ink on cream. Show labels and position for switches, focus with a 2 px strong-accent outline and 4 px offset, and a visible control boundary when needed. Use explicit foreground color and underline for links. Use the accent fill only alongside a legible state label or distinguishable high-contrast control cue. Keep text away from darkened inset edges. The shadow itself is decorative.

Under `@media (prefers-contrast: more)`, `theme.css` redefines `--color-shade` as `#B5B0A2` so every shadow deepens, and controls add a 1 px `--color-muted` border with Tailwind's `contrast-more:` variant.

Contrast uses WCAG relative luminance, with sRGB linearization breakpoint 0.04045 and `(Llighter + .05)/(Ldarker + .05)`.

| Foreground on cream | Ratio | AA use |
| --- | --- | --- |
| Ink | 15.87:1 | Normal text |
| Muted ink | 7.23:1 | Normal text, control outline |
| Strong terracotta | 4.59:1 | Normal text and non-text controls |
| Terracotta | 2.69:1 | Supplemental decoration with separate state cue |
| Shade | 1.46:1 | Decorative shadow |

Example utility usage: `bg-surface text-ink inset-shadow-sunken rounded-control`. Use `@tailwindcss/typography` with a `prose-orq` token bridge for markdown (including heading, code and link colors), because its CSS variables are internal to the plugin. A validated runtime color in a CSS custom property implements the provider's decorative marker. React sets that property through the CSSOM `style` object, never an inline `style` attribute in served HTML. Phase 0 verifies that the marker renders under the [CSP](http-ws-api.md#authentication) `style-src 'self'` in the browser and in WebView2. Text and focus remain token-based. Use system fonts and avoid network assets. Check keyboard focus, 4.5:1 normal text, 3:1 meaningful controls and fixed-viewport screenshots in phase 6.
