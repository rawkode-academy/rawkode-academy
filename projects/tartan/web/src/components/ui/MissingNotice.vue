<script setup lang="ts">
/**
 * What a page says when the thing it names does not exist, or the caller may not see it: the
 * gateway answers both with 404, so the words cover both. Not an error to retry.
 */
import type { RouteLocationRaw } from "vue-router";
import Button from "../ds/Button.vue";
import EmptyState from "./EmptyState.vue";

const props = defineProps<{ what: string; back: RouteLocationRaw; backLabel: string }>();
</script>

<template>
	<div data-missing>
		<EmptyState icon="search">
			<template #title>There's no <code>{{ props.what }}</code>, or you can't see it.</template>
			<Button :to="props.back" icon="arrow-left">{{ props.backLabel }}</Button>
		</EmptyState>
	</div>
</template>
