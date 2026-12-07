# Design

## D1: Extend nodes rather than add issue-specific ones

Inline title editing, per-property saving and the comment composer are variants of nodes the host already has (`heading`, `propertyEditor`, `markdownEditor`), so they are optional fields that older documents simply lack. Only two layouts have no existing node: `split` and `compose`. Nothing names issues: Kanban or any other extension can use them for its own entities.

## D2: Optimistic, per-field saves

A sidebar property, an in-place title and an in-place description show the new value the moment it is picked and post one action for that field alone (`{properties: {<name>: <value>}}`, `{title}`, `{body}`), holding background refreshes while it runs. The next render replaces the optimistic value; a refused or failed action (a toast) puts the old one back. Saving one field at a time keeps concurrent edits of other fields intact, as the panel layout's changed-only save already did.

## D3: Pages in a dialog, by address

A `link` with `dialog` still has the page's address (it opens as a page with a modifier key or in a new tab). The web resolves it as the router would, renders that page contribution in a dialog with the prop `dialog: true`, and closes the dialog on any navigation, so an action result's `navigate` (the new issue) both closes it and shows the result. A composer's "Create more" asks the host not to follow `navigate`, so it can empty itself and stay open.

## D4: Shortcuts

`link.shortcut` is one letter or digit, followed while no field, editor or dialog has focus and no modifier is held. The host shows it on the button and in `aria-keyshortcuts`.

## D5: An entity's panels join a split's aside

An entity page already gets every extension's `entity.panel:<kind>` beside it. When the page's document is a `split`, the host puts those panels at the end of the split's aside instead of a third column.
