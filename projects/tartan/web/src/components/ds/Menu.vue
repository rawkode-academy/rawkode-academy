<script setup lang="ts">
/**
 * A dropdown menu of actions, opened from the control in the `trigger` slot. Build it from
 * `items`, or from MenuItem, MenuSeparator and MenuLabel in the default slot.
 */
import { DropdownMenuContent, DropdownMenuPortal, DropdownMenuRoot, DropdownMenuTrigger } from "reka-ui";
import { menu } from "styled-system/recipes";
import MenuItem from "./MenuItem.vue";
import type { MenuEntry } from "./types.ts";

const open = defineModel<boolean>("open", { default: false });
const props = withDefaults(
	defineProps<{ items?: MenuEntry[]; side?: "top" | "bottom" | "left" | "right"; align?: "start" | "center" | "end"; label?: string }>(),
	{ side: "bottom", align: "start" },
);
const styles = menu();
</script>

<template>
	<DropdownMenuRoot v-model:open="open" :modal="false">
		<DropdownMenuTrigger as-child><slot name="trigger" /></DropdownMenuTrigger>
		<DropdownMenuPortal>
			<DropdownMenuContent
				:side="props.side"
				:align="props.align"
				:side-offset="4"
				:collision-padding="8"
				:class="styles.content"
				:aria-label="props.label"
			>
				<template v-for="(entry, i) in props.items ?? []" :key="i">
					<div v-if="entry.kind === 'separator'" role="separator" :class="styles.separator" />
					<div v-else-if="entry.kind === 'label'" :class="styles.label">{{ entry.label }}</div>
					<MenuItem
						v-else
						:icon="entry.icon"
						:shortcut="entry.shortcut"
						:danger="entry.danger"
						:disabled="entry.disabled"
						:checked="entry.checked"
						@select="(e: Event) => entry.onSelect?.(e)"
					>{{ entry.label }}</MenuItem>
				</template>
				<slot />
			</DropdownMenuContent>
		</DropdownMenuPortal>
	</DropdownMenuRoot>
</template>
