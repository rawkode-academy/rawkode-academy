<script setup lang="ts">
/** A bordered block. Most of a page is Sections; this is for what has to stand apart from it. */
import { css } from "@tartan/design-system/css";
import { card } from "@tartan/design-system/recipes";

const props = defineProps<{ title?: string; flush?: boolean }>();
const styles = card();
const actions = css({ display: "flex", gap: "2" });
</script>

<template>
	<section :class="styles.root">
		<header v-if="props.title || $slots.header || $slots.actions" :class="styles.header">
			<slot name="header"><h2 :class="styles.title">{{ props.title }}</h2></slot>
			<div v-if="$slots.actions" :class="actions"><slot name="actions" /></div>
		</header>
		<slot v-if="props.flush" />
		<div v-else :class="styles.body"><slot /></div>
		<footer v-if="$slots.footer" :class="styles.footer"><slot name="footer" /></footer>
	</section>
</template>
