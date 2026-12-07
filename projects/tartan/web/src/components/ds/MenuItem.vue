<script setup lang="ts">
/** One action in a Menu. */
import { DropdownMenuItem } from "reka-ui";
import { menu } from "styled-system/recipes";
import Icon from "../ui/Icon.vue";
import Kbd from "./Kbd.vue";
import type { IconName } from "./types.ts";

const props = withDefaults(defineProps<{ icon?: IconName; shortcut?: string[]; danger?: boolean; disabled?: boolean; checked?: boolean }>(), { checked: undefined });
const emit = defineEmits<{ select: [event: Event] }>();
const styles = menu();
</script>

<template>
	<DropdownMenuItem :class="styles.item" :disabled="props.disabled" :data-danger="props.danger ? '' : undefined" @select="emit('select', $event)">
		<span v-if="props.checked !== undefined" :class="styles.indicator"><Icon v-if="props.checked" name="check" :size="14" /></span>
		<Icon v-if="props.icon" :name="props.icon" :size="14" :class="styles.icon" />
		<slot />
		<span v-if="props.shortcut" :class="styles.shortcut"><Kbd :keys="props.shortcut" /></span>
	</DropdownMenuItem>
</template>
