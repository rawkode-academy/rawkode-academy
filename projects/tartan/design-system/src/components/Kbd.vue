<script setup lang="ts">
/** A shortcut, a cap for each key: `["Mod", "K"]` is ⌘ K on Apple platforms and Ctrl K elsewhere. */
import { computed } from "vue";
import { css } from "@tartan/design-system/css";
import { kbd } from "@tartan/design-system/recipes";

const props = withDefaults(defineProps<{ keys: string[]; tone?: "default" | "inverse" }>(), { tone: "default" });

const apple = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
const NAMES: Record<string, [apple: string, elsewhere: string]> = {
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
</script>

<template>
	<span :class="row"><kbd v-for="(k, i) in shown" :key="i" :class="kbd({ tone: props.tone })">{{ k }}</kbd></span>
</template>
