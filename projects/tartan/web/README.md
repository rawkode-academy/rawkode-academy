# Tartan web

The forge uses Astro and Vue with the [Tartan design system](../design-system/README.md).
Build the package before installing the app. Run these commands from `web/`.

```sh
npm --prefix ../design-system ci
npm --prefix ../design-system run build
npm ci
./scripts/sandbox-extensions.sh
npm run dev
```

The local package is copied so that Vue has a single instance. After changing the
package, rebuild it and run `npm ci` here again. Run `npm run check`, `npm test` and
`npm run build` before sending a change. In `../design-system` run `npm run check`,
`npm test`, `npm run test:browser` for the reference screens and `npm run test:web`
for real app routes using sandbox data. Set `TARTAN_CHROMIUM` to the Chromium binary
or install one with `npx playwright install chromium`.

`App.vue` renders the path and both sides of a `Page`. Route components use
`WorkSide` to move controls and panels into the work area. Standalone views render
both portions together. Opening the repository browser from the path or command
palette loads the tree on demand. A phone switches sides without remounting forms.

## Theming contract: Sett tokens as CSS custom properties

The package defines the Sett theme in `../design-system/src/theme`. Every semantic token is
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

## Extension UI

The web names no extension. A repository's tabs, pages, panels, widgets and commands come
from `GET …/repos/{repo}/contributions` (kept per repository by the registry in
`src/lib/contributions.ts`), and every contribution renders through one path: `ExtView`
posts `…/extensions/{ext}/render/{render}` and hands the `tartan-ui@2` document to
`UiRenderer`, which maps each node type to a component (`src/components/ext/nodes.ts`; a test
checks the map against `sdk/tartan-ui.schema.json`). Nodes style themselves with the Sett
tokens and recipes only, and an extension cannot add CSS or HTML: Markdown goes through
DOMPurify, and links are http(s) URLs, forge paths, or paths relative to the extension's base
page.

- **Routes.** Every extension page lives under `/:org/:repo/-/x/:ext/…`. An extension with a
  `repo.tab` also gets a short alias from its tab's title (`/acme/api/issues/7`,
  `/acme/api/boards/triage`), unless the name is reserved or already taken; aliases are
  resolved through the registry, never hardcoded.
- **Entities.** A page whose id is an entity kind that `entity.panel:<kind>` entries exist
  for, and whose route has one parameter, shows that entity: its panels render beside it with
  `{entity: {kind, id}}`.
- **Actions.** Buttons, forms, editors and board moves run declared actions; the result's
  toast, navigation, replacing document and invalidations are applied in
  `src/lib/ui-actions.ts`. Board moves show at once and are put back when refused (a conflict
  included). Documents with `refreshOn`, and boards, render again every poll interval while
  the page is visible.

## Sandbox

Sandbox mode (Settings, or `tartan.settings.v1` `{"sandbox": true}` in `localStorage`) answers
the gateway's API in the browser. Extensions run for real: `src/lib/sandbox/ext/` holds Issues,
Kanban and the fixture as wasm components transpiled by jco, which `src/lib/sandbox/host.ts`
runs against SQLite in memory (sql.js) with the forge's rules (read-only calls for readers,
events delivered after a call, badges). Those files are built, not committed: generate them
before running the sandbox or the tests, and again after changing an extension:

```sh
./scripts/sandbox-extensions.sh   # needs cargo (wasm32-unknown-unknown), jq, wasm-tools and npm
```

With `TARTAN_EXTENSION_PACKAGES` naming a directory of already built packages (`issues`,
`kanban`, `openspec`, `adr`, `reviews`, `delivery` and `fixture`, as `scripts/build-extension.sh` writes them or as published to the
module registry), the script only transpiles them.
