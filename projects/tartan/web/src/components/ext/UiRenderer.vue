<script setup lang="ts">
/** Renders a `tartan-ui@2` document with the host services its nodes use (`ctx`). */
import { provide } from "vue";
import type { UiDocument } from "../../lib/tartan-ui.ts";
import { type UiContext, uiContextKey } from "../../lib/ui-context.ts";
import { UiNodeView } from "./nodes.ts";

const props = defineProps<{ doc: UiDocument; ctx: UiContext }>();
provide(uiContextKey, props.ctx);
</script>

<template>
	<UiNodeView :node="props.doc.root" />
</template>
