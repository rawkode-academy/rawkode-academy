<script setup lang="ts">
/**
 * A page of the forge: the thing you came for in the default slot, the work around it in
 * `work`. The path goes in `place`, search and the inbox in `tools`; the two sit level. On a
 * phone a switch at the bottom shows one side at a time, and v-model:side holds which.
 */
import { computed } from "vue";
import { page } from "@tartan/design-system/recipes";

const side = defineModel<"main" | "work">("side", { default: "main" });
const props = withDefaults(
	defineProps<{
		/** The page's name, repeated at the top of the work side where a phone shows it alone. */
		title?: string;
		/** What a phone's switch calls each side. */
		mainLabel?: string;
		workLabel?: string;
		/** No switch: a phone shows both sides, one above the other. */
		stacked?: boolean;
	}>(),
	{ mainLabel: "Code", workLabel: "Work" },
);
const styles = computed(() => page({ side: props.stacked ? undefined : side.value, switchable: !props.stacked }));
const show = (next: "main" | "work") => {
	side.value = next;
	if (typeof window !== "undefined") window.scrollTo({ top: 0 });
};
</script>

<template>
	<div :class="styles.root">
		<main :class="styles.main" :data-side="side">
			<div data-page-top><slot name="place" /></div>
			<slot />
		</main>
		<aside :class="styles.aside" :aria-label="props.workLabel">
			<div data-page-top>
				<slot name="tools" />
				<h1 v-if="props.title && !props.stacked" :class="styles.title">{{ props.title }}</h1>
			</div>
			<slot name="work" />
		</aside>
		<nav v-if="!props.stacked" :class="styles.switch" aria-label="Side">
			<button type="button" :class="styles.switchItem" :aria-pressed="side === 'main'" @click="show('main')">{{ props.mainLabel }}</button>
			<button type="button" :class="styles.switchItem" :aria-pressed="side === 'work'" @click="show('work')">{{ props.workLabel }}</button>
		</nav>
	</div>
</template>
