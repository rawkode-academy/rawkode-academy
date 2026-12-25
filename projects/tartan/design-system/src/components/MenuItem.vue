<script setup lang="ts">
/** One action in a Menu, or one place to go when given `to` or `href`. */
import { computed, inject, onBeforeUnmount, useId } from "vue";
import { menu } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import { menuContext } from "./internal/menu.ts";
import { Press } from "./internal/Press.ts";
import Kbd from "./Kbd.vue";
import type { IconName, To } from "./types.ts";

const props = withDefaults(
	defineProps<{
		icon?: IconName;
		shortcut?: string[];
		danger?: boolean;
		disabled?: boolean;
		/** A setting that is on or off, shown with a check. */
		checked?: boolean;
		/** Stay open after a press, for a setting someone may change twice. */
		keepOpen?: boolean;
		to?: To;
		href?: string;
	}>(),
	{ checked: undefined },
);
const emit = defineEmits<{ select: [event: Event] }>();

const context = inject(menuContext);
if (!context) throw new Error("MenuItem must be inside a Menu");
const value = useId();
onBeforeUnmount(context.register(value, () => emit("select", new Event("select"))));

const attrs = computed(() => {
	const base = { value, disabled: props.disabled, closeOnSelect: props.keepOpen ? false : undefined };
	return props.checked === undefined
		? context.api.value.getItemProps(base)
		: context.api.value.getOptionItemProps({ ...base, type: "checkbox", checked: props.checked });
});
const styles = menu();
</script>

<template>
	<Press as="div" :to="props.to" :href="props.href" v-bind="attrs" :class="styles.item" :data-danger="props.danger ? '' : undefined">
		<span v-if="props.checked !== undefined" :class="styles.indicator"><Icon v-if="props.checked" name="check" /></span>
		<Icon v-if="props.icon" :name="props.icon" :class="styles.icon" />
		<slot />
		<span v-if="props.shortcut" :class="styles.shortcut"><Kbd :keys="props.shortcut" /></span>
	</Press>
</template>
