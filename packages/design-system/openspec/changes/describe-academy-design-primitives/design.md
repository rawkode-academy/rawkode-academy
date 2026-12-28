## Context

Source snapshot for `packages/design-system` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Compile a shared vocabulary of styles

Panda scans TypeScript and Vue under src with strict tokens and preflight disabled. Recipes and style fragments use semantic colours with dark overrides, typography, breakpoints at 640 and 1024 pixels and a reduced-motion condition. A narrow watch-page global rule adjusts scroll padding when motion and scroll-driven animation support allow it. Consumers import the generated stylesheet and select recipes through the root entry. CSS, pattern, token and helper paths point into styled-system. The optional library build also runs panda lib for distribution.

### Delegate interactive state to controls

The Vue entry exposes Button, Dialog, Tabs and NavigationDrawer. The button uses a native control or anchor with matching recipe inputs. Ark UI manages tabs and dialogs. The packages exchange props, events and named slots in the current page. A caller owns labels for icon-only actions, application permissions and persistence. A disabled visual affordance is not authorisation.

## Operational limits and recovery

The check task builds, checks generated output and runs Vue type checking. Rebuild after configuration or recipe changes before diagnosing a consumer import; the README says `styled-system/` should be regenerated whenever `panda.config.ts` changes. Pull request checks omit the production environment. The source check does not verify a pixel baseline or keyboard navigation in every host.

## Evidence

- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/README.md)
- [`package.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/package.json)
- [`panda.config.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/panda.config.ts)
- [`src/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/src/index.ts)
- [`src/recipes/button.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/src/recipes/button.ts)
- [`src/recipes/academyWatch.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/src/recipes/academyWatch.ts)
- [`src/vue/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/src/vue/index.ts)
- [`src/vue/Button.vue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/src/vue/Button.vue)
- [`src/vue/Tabs.vue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/src/vue/Tabs.vue)
- [`src/vue/Dialog.vue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/src/vue/Dialog.vue)
- [`src/vue/NavigationDrawer.vue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/src/vue/NavigationDrawer.vue)
- [`/projects/rawkode.academy/website/scripts/check-academy-shell.mjs`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/scripts/check-academy-shell.mjs)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/design-system/env.cue)
