<script setup lang="ts">
/**
 * A modal dialog, or a side sheet with `placement="right"`. It traps focus, closes on Escape
 * or a click on the scrim (unless `persistent`), and returns focus to what opened it. On a
 * phone a centred dialog rises from the bottom as a sheet.
 *
 * Slots: `trigger` (optional; or drive it with v-model:open), default (the body), `footer`
 * (actions, receiving `{ close }`), `header-actions`.
 */
import { DialogClose, DialogContent, DialogDescription, DialogOverlay, DialogPortal, DialogRoot, DialogTitle, DialogTrigger, VisuallyHidden } from "reka-ui";
import { dialog } from "styled-system/recipes";
import IconButton from "./IconButton.vue";

const open = defineModel<boolean>("open", { default: false });
const props = withDefaults(
	defineProps<{
		title: string;
		description?: string;
		size?: "sm" | "md" | "lg" | "xl";
		placement?: "center" | "right" | "top";
		/** Keep it open on a click outside: for a form with unsaved input. */
		persistent?: boolean;
		hideTitle?: boolean;
		hideClose?: boolean;
	}>(),
	{ size: "md", placement: "center" },
);
const emit = defineEmits<{ close: [] }>();
const styles = dialog({ size: props.size, placement: props.placement });
const close = () => {
	open.value = false;
	emit("close");
};
/** Focus the field marked `autofocus`, else the first field, else the dialog's first control. */
const focusFirst = (event: Event) => {
	const content = (event.target as HTMLElement | null) ?? null;
	const body = content?.querySelector?.("[data-dialog-body]") ?? document.querySelector("[data-dialog-body]");
	const target = body?.querySelector<HTMLElement>("[autofocus], input:not([type=hidden]), textarea, select");
	if (target) {
		event.preventDefault();
		target.focus();
	}
};
const outside = (event: Event) => {
	if (props.persistent) event.preventDefault();
};
</script>

<template>
	<DialogRoot v-model:open="open">
		<DialogTrigger v-if="$slots.trigger" as-child><slot name="trigger" /></DialogTrigger>
		<DialogPortal>
			<DialogOverlay :class="styles.overlay" />
			<div :class="styles.positioner">
				<DialogContent :class="styles.content" @pointer-down-outside="outside" @interact-outside="outside" @open-auto-focus="focusFirst" @close-auto-focus="emit('close')">
					<div :class="styles.header">
						<div>
							<VisuallyHidden v-if="props.hideTitle"><DialogTitle>{{ props.title }}</DialogTitle></VisuallyHidden>
							<DialogTitle v-else :class="styles.title">{{ props.title }}</DialogTitle>
							<DialogDescription v-if="props.description" :class="styles.description">{{ props.description }}</DialogDescription>
						</div>
						<slot name="header-actions" />
						<DialogClose v-if="!props.hideClose" as-child>
							<span :class="styles.close"><IconButton icon="x" label="Close" no-tooltip /></span>
						</DialogClose>
					</div>
					<div :class="styles.body" data-dialog-body><slot :close="close" /></div>
					<div v-if="$slots.footer" :class="styles.footer"><slot name="footer" :close="close" /></div>
				</DialogContent>
			</div>
		</DialogPortal>
	</DialogRoot>
</template>
