<script setup lang="ts">
/** How an option shows in a list or a trigger: its dot, avatar or icon, label and description. */
import { css } from "styled-system/css";
import Icon from "../ui/Icon.vue";
import Avatar from "./Avatar.vue";
import type { Option } from "./types.ts";

const props = defineProps<{ option: Option; compact?: boolean }>();
const styles = {
	row: css({ display: "inline-flex", alignItems: "center", gap: "2", minW: "0" }),
	dot: css({ w: "2.5", h: "2.5", borderRadius: "full", flexShrink: 0 }),
	text: css({ display: "flex", flexDirection: "column", minW: "0" }),
	label: css({ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	description: css({ fontSize: "sm", color: "fg.muted", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	icon: css({ color: "fg.muted" }),
};
</script>

<template>
	<span :class="styles.row">
		<span
			v-if="props.option.hue"
			:class="styles.dot"
			:style="{ background: `var(--colors-label-${props.option.hue}-solid)` }"
			aria-hidden="true"
		/>
		<Avatar v-else-if="props.option.avatar" :name="props.option.avatar.name" :src="props.option.avatar.src" size="xs" />
		<Icon v-else-if="props.option.icon" :name="props.option.icon" :size="14" :class="styles.icon" />
		<span :class="styles.text">
			<span :class="styles.label">{{ props.option.label }}</span>
			<span v-if="props.option.description && !props.compact" :class="styles.description">{{ props.option.description }}</span>
		</span>
	</span>
</template>
