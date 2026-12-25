<script setup lang="ts">
/** The name of the page, a line about it, and what you can do to it. */
import { pageTitle } from "@tartan/design-system/recipes";

const props = defineProps<{ title: string; /** An issue or pull request's number, after its title. */ number?: string | number; summary?: string }>();
const styles = pageTitle();
</script>

<template>
	<header :class="styles.root">
		<slot name="icon" />
		<div :class="styles.text">
			<h1 :class="styles.title"><slot name="title">{{ props.title }}</slot> <span v-if="props.number !== undefined" :class="styles.number">{{ props.number }}</span></h1>
			<p v-if="props.summary || $slots.default" :class="styles.summary"><slot>{{ props.summary }}</slot></p>
		</div>
		<div v-if="$slots.actions" :class="styles.actions"><slot name="actions" /></div>
	</header>
</template>
