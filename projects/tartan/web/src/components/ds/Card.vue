<script setup lang="ts">
/** A bordered surface with an optional header (title and actions) and footer. */
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";

const props = defineProps<{ title?: string; flush?: boolean }>();
const styles = card();
const footer = css({ px: "4", py: "3", borderTopWidth: "1px", borderColor: "border.default", bg: "bg.subtle", display: "flex", gap: "2", justifyContent: "flex-end", flexWrap: "wrap" });
</script>

<template>
	<section :class="styles.root">
		<header v-if="props.title || $slots.header || $slots.actions" :class="styles.header">
			<slot name="header"><h2 :class="styles.title">{{ props.title }}</h2></slot>
			<div v-if="$slots.actions" :class="css({ display: 'flex', gap: '2' })"><slot name="actions" /></div>
		</header>
		<slot v-if="props.flush" />
		<div v-else :class="styles.body"><slot /></div>
		<footer v-if="$slots.footer" :class="footer"><slot name="footer" /></footer>
	</section>
</template>
