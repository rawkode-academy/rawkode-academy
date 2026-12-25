<script setup lang="ts">
/** How an option looks in a list or a control: its dot, avatar or icon, its label, its description. */
import { css } from "@tartan/design-system/css";
import Avatar from "./Avatar.vue";
import Icon from "./Icon.vue";
import type { Option } from "./types.ts";

const props = defineProps<{ option: Option; compact?: boolean }>();
const styles = {
	row: css({ display: "inline-flex", alignItems: "center", gap: "2", minW: "0" }),
	dot: css({ w: "2.5", h: "2.5", borderRadius: "full", flexShrink: 0 }),
	text: css({ display: "flex", flexDirection: "column", minW: "0" }),
	label: css({ truncate: true }),
	description: css({ fontSize: "sm", fontWeight: "normal", color: "fg.muted", truncate: true }),
	icon: css({ color: "fg.muted" }),
};
</script>

<template>
	<span :class="styles.row">
		<span v-if="props.option.hue" :class="styles.dot" :style="{ background: `var(--colors-label-${props.option.hue}-solid)` }" aria-hidden="true" />
		<Avatar v-else-if="props.option.avatar" :name="props.option.avatar.name" :src="props.option.avatar.src" size="xs" />
		<Icon v-else-if="props.option.icon" :name="props.option.icon" :class="styles.icon" />
		<span :class="styles.text">
			<span :class="styles.label">{{ props.option.label }}</span>
			<span v-if="props.option.description && !props.compact" :class="styles.description">{{ props.option.description }}</span>
		</span>
	</span>
</template>
