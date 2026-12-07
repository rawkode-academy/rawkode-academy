<script setup lang="ts">
/**
 * A keyboard shortcut, one key per cap: `["Mod", "K"]` shows ⌘ K on Apple platforms and
 * Ctrl K elsewhere.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { kbd } from "styled-system/recipes";

const props = defineProps<{ keys: string[]; tone?: "default" | "inverse" }>();

const apple = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
const NAMES: Record<string, [string, string]> = {
	Mod: ["⌘", "Ctrl"],
	Alt: ["⌥", "Alt"],
	Shift: ["⇧", "Shift"],
	Enter: ["↵", "Enter"],
	Escape: ["Esc", "Esc"],
	ArrowUp: ["↑", "↑"],
	ArrowDown: ["↓", "↓"],
};
const shown = computed(() => props.keys.map((k) => NAMES[k]?.[apple ? 0 : 1] ?? k));
const row = css({ display: "inline-flex", gap: "0.5", alignItems: "center" });
const inverse = css({ bg: "transparent", color: "inherit", opacity: 0.75, borderColor: "currentColor" });
</script>

<template>
	<span :class="row">
		<kbd v-for="(k, i) in shown" :key="i" :class="[kbd(), props.tone === 'inverse' && inverse]">{{ k }}</kbd>
	</span>
</template>
