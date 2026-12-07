# Proposal

## Why

Opening and editing an issue feels primitive next to the trackers people use every day. The new-issue page is a long form with one full-width control per property; an issue's title cannot be edited from its page; its properties are a grid of form controls saved together behind a save bar; its description sits in a card behind an Edit button; and comments are cards followed by a bare textarea. Every one of these is drawn by the host from `tartan-ui@2`, so the fix belongs in the host's nodes, not in extension CSS or JavaScript (there is none).

## What Changes

- **`tartan-ui@2` grows, compatibly.** New nodes `split` (content beside a narrower aside, where an entity's page also shows the entity's panels) and `compose` (a new entity's title, Markdown body and property pickers, with an optional "Create more" toggle). New optional fields: `heading.onSave`/`name`/`maxLength` (a title edited in place), `link.dialog` (open a page of the same extension in a dialog over the current one, rendered with the prop `dialog: true`) and `link.shortcut` (a single key), `propertyEditor.layout` (`panel` as today, or `sidebar`: one row per property, each picked in a popover and saved as soon as it changes, shown at once), `markdownEditor.variant` (`document` edited in place, or `composer`, emptied once posted) and `submitText`, and timeline items' `icon` and `variant: comment`. Documents valid before stay valid and render as before.
- **The forge's check** accepts the two new node types; the SDK gains builders (`split`, `compose`, `heading_editable`, `in_dialog`, `property_sidebar`, `markdown_composer`) and `Moment` gains `icon`, `body` and `comment`.
- **Issues 0.9.0.** The list's New issue button opens the page `new` in a dialog (key `c`); `new` is a `compose` node (writers get property pickers, starting at the defaults); `create` also takes the composer's typed values under `properties`. The issue page is a `split`: an editable title, the description edited in place, the activity (opened, comments, closed) as a timeline and a comment composer, beside the properties as a sidebar.
- **The web** renders the new nodes with the design system's primitives (Dialog, Popover, OptionList, InlineEdit, MarkdownEditor, Avatar) and applies an action's `navigate` only when the composer is not making more.

## Capabilities

### Modified Capabilities
- `extension-contributions`: the `tartan-ui@2` nodes and fields above.
- `issues-extension`: the new-issue composer in a dialog, and the issue page's in-place editing and activity.
