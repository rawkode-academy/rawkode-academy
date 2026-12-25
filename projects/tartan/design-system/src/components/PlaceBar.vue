<script setup lang="ts">
/**
 * The path to where you are, and the way around: every step is a page. A step with `beside`
 * opens the places next to it, with a box to find one. There is no sidebar.
 */
import { place } from "@tartan/design-system/recipes";
import { Press } from "./internal/Press.ts";
import JumpMenu from "./JumpMenu.vue";
import type { JumpItem, To } from "./types.ts";

export interface PlaceStep {
	label: string;
	to?: To;
	href?: string;
	/** Makes the step a list of places instead of a link. */
	beside?: { items: JumpItem[]; label: string; current?: string; all?: { label: string; to?: To; href?: string } };
}

const props = withDefaults(defineProps<{ steps: PlaceStep[]; home?: { label: string; to?: To; href?: string } }>(), { home: () => ({ label: "Tartan", href: "/" }) });
const emit = defineEmits<{ jump: [value: string] }>();
const styles = place();
</script>

<template>
	<nav aria-label="Where you are" :class="styles.root">
		<Press :to="props.home.to" :href="props.home.href" :class="styles.home">{{ props.home.label }}</Press>
		<span v-for="(step, i) in props.steps" :key="i" :class="styles.step">
			<span aria-hidden="true" :class="styles.separator">/</span>
			<JumpMenu v-if="step.beside" :items="step.beside.items" :label="step.beside.label" :current="step.beside.current" :all="step.beside.all" :placeholder="step.label" @select="(value: string) => emit('jump', value)" />
			<Press v-else as="span" :to="step.to" :href="step.href" :class="styles.link" :aria-current="i === props.steps.findLastIndex((s) => !s.beside) ? 'page' : undefined">{{ step.label }}</Press>
		</span>
	</nav>
</template>
