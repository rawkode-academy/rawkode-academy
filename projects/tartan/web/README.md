# Tartan web

The forge's web interface: an Astro + Vue single-page app styled with Panda CSS.
`npm run dev` serves it against a gateway; `npm test`, `npm run check` and `npm run build`
verify it.

## Theming contract: Sett tokens as CSS custom properties

The interface's design system, Sett, is defined in `panda.config.ts`. Every semantic token is
published on `:root` as a CSS custom property, switched for dark mode by
`[data-theme=dark]` on `<html>`. Extension-rendered UI should use these names, not raw
colours; they are stable, and a rename comes with a migration.

| Purpose | Custom properties |
| --- | --- |
| Surfaces | `--colors-bg-canvas`, `--colors-bg-surface`, `--colors-bg-subtle`, `--colors-bg-muted`, `--colors-bg-raised` |
| Text | `--colors-fg-default`, `--colors-fg-muted`, `--colors-fg-subtle` (all at least 4.5:1 on canvas, surface and subtle) |
| Lines | `--colors-border-default`, `--colors-border-strong`, `--colors-focus` |
| Accent (loden) | `--colors-accent-solid`, `--colors-accent-emphasis`, `--colors-accent-contrast` (text on solid), `--colors-accent-fg`, `--colors-accent-subtle`, `--colors-accent-border`, `--colors-accent-ring` |
| Status | `--colors-{success,danger,warning,info}-{solid,fg,subtle,border}`, `--colors-closed` |
| Label hues | `--colors-label-{loden,madder,ochre,woad,heather,moss,rust,slate}-{solid,fg,bg,border}` |
| Type | `--fonts-body`, `--fonts-mono`, `--font-sizes-{xs,sm,md,lg,xl,2xl,3xl}` (11, 12, 13, 14, 16, 20, 24px; 13 is body) |
| Shape and depth | `--radii-{sm,md,lg}` (4, 6, 8px), `--shadows-xs` (resting), `--shadows-md` (popovers and toasts) |
| Motion | `--durations-fast` (100ms), `--durations-normal` (160ms), `--easings-default`; all motion stops under `prefers-reduced-motion` |
| Signature | `--gradients-sett`, the loden, madder and ochre stripe |

The tartan-ui tones (`neutral`, `info`, `success`, `warning`, `danger`, `muted`) map to the
`badge` recipe's tones of the same names. A select option is coloured by a label hue hashed
from its value, unless the property declares one in `colors`.
