<script setup lang="ts">
/**
 * A dialog over the page, or a sheet at its side with `placement="right"`. It keeps focus
 * inside, closes on Escape or a press on the page behind (unless `persistent`), and hands
 * focus back. On a phone it rises from the bottom.
 *
 * Slots: `trigger` (or drive it with v-model:open), the body, `footer` and `header-actions`;
 * the body and footer receive `{ close }`.
 */
import { computed, useId, useTemplateRef } from "vue";
import * as machine from "@zag-js/dialog";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { cx } from "@tartan/design-system/css";
import { dialog } from "@tartan/design-system/recipes";
import IconButton from "./IconButton.vue";
import { Merge } from "./internal/slot.ts";

const open = defineModel<boolean>("open", { default: false });
const props = withDefaults(
	defineProps<{
		title: string;
		description?: string;
		size?: "sm" | "md" | "lg" | "xl";
		placement?: "center" | "right" | "top";
		/** Stay open when the page behind is pressed: for a form with unsaved input. */
		persistent?: boolean;
		hideTitle?: boolean;
		hideClose?: boolean;
		/** For a question that needs an answer before anything else. */
		alert?: boolean;
	}>(),
	{ size: "md", placement: "center" },
);
const emit = defineEmits<{ close: [] }>();
defineOptions({ inheritAttrs: false });

const body = useTemplateRef<HTMLElement>("body");
/** The field marked `autofocus`, else the first field, else whatever comes first. */
const first = () => body.value?.querySelector<HTMLElement>("[autofocus]") ?? body.value?.querySelector<HTMLElement>("input:not([type=hidden]), textarea, select") ?? null;

const id = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({
		id: `dialog-${id}`,
		open: open.value,
		role: props.alert ? ("alertdialog" as const) : ("dialog" as const),
		initialFocusEl: first,
		onInteractOutside: (event: Event) => props.persistent && event.preventDefault(),
		onOpenChange: (details: { open: boolean }) => {
			open.value = details.open;
			if (!details.open) emit("close");
		},
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const close = () => api.value.setOpen(false);
const styles = computed(() => dialog({ size: props.size, placement: props.placement }));
</script>

<template>
	<Merge v-if="$slots.trigger" v-bind="api.getTriggerProps()"><slot name="trigger" /></Merge>
	<Teleport v-if="api.open" to="body">
		<div v-bind="api.getBackdropProps()" :class="styles.overlay" />
		<div v-bind="api.getPositionerProps()" :class="styles.positioner">
			<div v-bind="{ ...$attrs, ...api.getContentProps() }" :class="styles.content">
				<div :class="styles.header">
					<div :class="cx(props.hideTitle && !props.description && 'sr-only')">
						<h2 v-bind="api.getTitleProps()" :class="[styles.title, props.hideTitle && 'sr-only']">{{ props.title }}</h2>
						<p v-if="props.description" v-bind="api.getDescriptionProps()" :class="styles.description">{{ props.description }}</p>
					</div>
					<slot name="header-actions" />
					<IconButton v-if="!props.hideClose" icon="x" label="Close" no-tooltip :class="styles.close" @click="close" />
				</div>
				<div ref="body" :class="styles.body"><slot :close="close" /></div>
				<div v-if="$slots.footer" :class="styles.footer"><slot name="footer" :close="close" /></div>
			</div>
		</div>
	</Teleport>
</template>
