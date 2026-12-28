## Context

Source snapshot for `packages/rich-text` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Choose an entrypoint by task

The root exports node and mark types, inline grouping, HTML and text conversion. The markdown subpath uses unified and remark for Markdown and MDX and can convert back through mdast. The schema subpath builds a cached TipTap schema and validates with ProseMirror parsing and node checks. Callers decide when to validate untrusted stored JSON. There is no database, network service or implicit save.

### Convert only recognised authoring constructs

The converter interprets a limited syntax for imported components, relative assets and the thumbnail helper. It resolves images through caller hooks and recognises code metadata, heading IDs, table alignment and supported marks. The default HTML path escapes values and filters script and data schemes in URL-bearing attributes. Custom render hooks supply markup directly and therefore own its safety.

## Operational limits and recovery

A RichTextError can include file, line and column for invalid input. A schema validation error concerns the stored shape or attributes and requires correcting the document. The synchronous renderer rejects asynchronous hooks. Use the async entrypoint for deferred rendering. A round trip can normalise syntax and omit non-semantic formatting. Conversion is not a general JavaScript runtime.

## Evidence

- [`package.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/package.json)
- [`src/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/src/index.ts)
- [`src/types.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/src/types.ts)
- [`src/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/src/schema.ts)
- [`src/html.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/src/html.ts)
- [`src/text.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/src/text.ts)
- [`src/inline.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/src/inline.ts)
- [`src/markdown/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/src/markdown/index.ts)
- [`src/markdown/components.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/src/markdown/components.ts)
- [`src/markdown/from.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/src/markdown/from.ts)
- [`src/markdown/to.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/src/markdown/to.ts)
- [`tests/corpus.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/tests/corpus.test.ts)
- [`tests/rich-text.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/rich-text/tests/rich-text.test.ts)
- [`/projects/rawkode.academy/website/src/lib/articles/source.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/articles/source.ts)
