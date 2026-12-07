<script setup lang="ts">
/**
 * A person or an org: their picture, else their initials on a hue chosen from the name, so the
 * same person is the same colour everywhere. A square avatar (a group or repository) is woven:
 * a small tartan in its hue, with the initial over it.
 */
import { computed, ref, watch } from "vue";
import { avatar } from "styled-system/recipes";
import { hueOf } from "../../lib/hue.ts";
import { settStripes, tartan } from "../../lib/tartan.ts";

const props = withDefaults(
	defineProps<{ name: string; src?: string | null; size?: "xs" | "sm" | "md" | "lg" | "xl"; shape?: "circle" | "square"; label?: boolean }>(),
	{ size: "md", shape: "circle" },
);

const initials = computed(() => {
	const words = props.name.replace(/^[@.]+/, "").split(/[\s._@-]+/).filter(Boolean);
	if (!words.length) return "?";
	return (words.length > 1 && props.size !== "xs" ? words[0]![0]! + words[1]![0]! : words[0]![0]!).toUpperCase();
});
const hue = computed(() => hueOf(props.name));
const woven = computed(() => {
	if (props.shape !== "square" || (props.src && !failed.value)) return undefined;
	const h = `var(--colors-label-${hue.value}-solid)`;
	return {
		background: tartan(h, settStripes(h, "var(--colors-bg-canvas)", "var(--colors-warning-solid)", "var(--colors-fg-default)"), { opacity: 42 }),
		color: "#fff",
		textShadow: "0 1px 2px rgb(0 0 0 / 0.55)",
		borderColor: "rgb(0 0 0 / 0.12)",
	};
});
const failed = ref(false);
watch(() => props.src, () => (failed.value = false));
const img = { width: "100%", height: "100%", objectFit: "cover" } as const;
</script>

<template>
	<span
		:class="avatar({ size: props.size, shape: props.shape, hue })"
		:title="props.label ? props.name : undefined"
		:role="props.label ? 'img' : undefined"
		:aria-label="props.label ? props.name : undefined"
		:aria-hidden="props.label ? undefined : 'true'"
		:style="woven"
	>
		<img v-if="props.src && !failed" :src="props.src" alt="" :style="img" @error="failed = true" />
		<template v-else>{{ initials }}</template>
	</span>
</template>
