# Tartan design system

What Tartan looks like and how it behaves: a [Panda CSS](https://panda-css.com) 2 theme and 58
Vue components, with [Zag](https://zagjs.com) 2 state machines under the ones whose behaviour is
hard to get right.

`npm run dev` serves the reference: every component, and eight whole screens made of them.

## What it is like

A page has two sides. The thing you came for is on the left, on paper; the work around it is on
the right, on mist. The path at the top is the way around, so there is no sidebar and there are
no tabs between pages. On a phone the two sides become a switch.

Colour means something or it isn't there:

| Colour | Means | Token |
| --- | --- | --- |
| Loch | You can press it, or it is open | `accent`, `info` |
| Heather | A folder, or it has landed | `closed` |
| Moss | Passed, added | `success` |
| Gorse | Waiting, running | `warning` |
| Rowan | Failed, removed | `danger` |
| Lichen | The one you picked | `bg.selected` |

The type is Atkinson Hyperlegible, whose letters are drawn not to be mistaken for each other. The
one tartan thing is `Weave`, a repository's activity; repositories' own icons do the rest.

When you add to it:

- Say it in words, with `Section` and `Item`, before reaching for a `Card`, a `Badge` or a border.
- One `solid` button in a view.
- Never tell a state by colour alone. `StatusMark` gives each its own shape.
- Use semantic tokens (`fg.muted`), never a raw colour. `tests/contrast.test.ts` holds every pair
  of text and ground to 4.5:1, in light and dark.

## Use it

The app needs Panda 2.8 and Vue 3.5.

```ts
// panda.config.ts
import { defineConfig } from "@pandacss/dev";

export default defineConfig({
	designSystem: "@tartan/design-system",
	include: ["./src/**/*.{ts,vue,astro}"],
	jsxFramework: "vue",
	outdir: "styled-system",
});
```

```css
/* The style sheet Panda writes into. */
@layer reset, base, tokens, recipes, utilities;
```

```vue
<script setup lang="ts">
import "@tartan/design-system/fonts.css";
import { Item, Page, PageTitle, PlaceBar, Section } from "@tartan/design-system";
</script>

<template>
	<Page title="monorepo" work-label="Work, 2 waiting">
		<template #place><PlaceBar :steps="[{ label: 'rawkode-academy', to: '/rawkode-academy' }, { label: 'monorepo', to: '/rawkode-academy/monorepo' }]" /></template>
		<PageTitle title="monorepo" summary="76 projects, MIT licence" />
		<template #work>
			<Section title="Pull requests" count="4 open">
				<Item status="running" title="Retry landings" meta="83, tartan / test is running" to="/rawkode-academy/monorepo/pulls/83" />
			</Section>
		</template>
	</Page>
</template>
```

- Don't add the package to `include`, and don't list Panda's presets: `designSystem` brings both.
- `<html data-theme="dark">` switches to dark. Without it, light.
- `to` uses the app's own `RouterLink` if there is one, and is a plain link if not.
- Mount `Toaster` once; `notify("Landed", "success")` shows a toast from anywhere.
- The app's own tokens go in `theme.extend`.

## The components

| For | Use |
| --- | --- |
| The page | `Page` `PlaceBar` `PageTools` `PageTitle` `Section` |
| Work | `Item` `StatusMark` `LandPanel` `BuildSteps` `TaskList` `Timeline` `TimelineEvent` `Comment` `CommentBox` `Facts` `Fact` |
| Code | `FileList` `CodeLines` `DiffLines` `RepoIcon` `Weave` `CopyButton` `Prose` |
| Doing | `Button` `IconButton` `Menu` `MenuItem` `MenuLabel` `MenuSeparator` `JumpMenu` |
| Asking | `Field` `Input` `Textarea` `Select` `Combobox` `Picker` `OptionList` `OptionLabel` `Checkbox` `Switch` `RadioGroup` `InlineEdit` |
| Over the page | `Dialog` `Popover` `Tooltip` `Toaster` |
| Showing | `DataTable` `Tabs` `Collapsible` `Card` `Alert` `EmptyState` `Skeleton` `Badge` `Avatar` `Kbd` `Icon` `Spinner` |

`Select` is for a short list, `Combobox` for one people search from a field, `Picker` for one they
search from a button, and `JumpMenu` for places to go. Each component's file says what it is for
and what its props mean.

An extension's section takes `from`, as in `<Section title="Specifications" from="OpenSpec">`. On
an extension's own page the left is the extension's and the right stays Tartan's: see
`reference/screens/Extension.vue`.

## The theming contract

Every semantic colour is a custom property on `:root`, and extension-rendered UI relies on the
names listed in `web/README.md`. All of them are here with new values, and `tests/theme.test.ts`
fails if one goes missing. `bg.work`, `bg.selected`, `diff.*` and `weave.*` are new. The eight
label hues keep their names, though some colours have moved.

## Zag 2

Zag 2 has no stable release yet, so its 15 packages are pinned to exactly `2.0.0-next.7`. Move them
together, and run `npm run test:browser` when you do: it works every one of them from the keyboard
in Chromium, and fails on anything Vue or Zag warns about. Two things it has already caught:

- Items must sit inside `getListProps()`, or arrow keys silently do nothing.
- A toast's content must sit inside `getContentProps()`, or its height is wrong.

## Work on it

| Command | Does |
| --- | --- |
| `npm run dev` | The reference app |
| `npm run check` | Types |
| `npm test` | Contrast, the contract, the components |
| `npm run test:browser` | Keyboard and accessibility, in Chromium (`npx playwright install chromium` first, or set `TARTAN_CHROMIUM`) |
| `npm run build` | What an app installs, into `dist/` and `styled-system/` |

`src/theme` holds the palette, the tokens and the recipes; `src/components` the components.
`panda lib` writes most of `exports` in `package.json`, so don't edit those by hand.

## Working on Tartan

Run `npm ci && npm run build` here first. In `../web` run `npm ci`. The app
installs a copy of this package through `file:../design-system` so both use one
Vue runtime. Repeat the build and the app install after changing the package.

Run `scripts/sandbox-extensions.sh` in `../web` to build the sample guests.
Run `npm run test:web` here with Chromium available. These tests start a loopback
Astro server, use the browser's local sandbox data and exercise Tartan's own
routes. The separate `test:browser` suite checks the reference app.

The forge imports components through `web/src/components/ds/index.ts`.
`MarkdownEditor`, `PalettePicker` and `Tartan` live in the app.
