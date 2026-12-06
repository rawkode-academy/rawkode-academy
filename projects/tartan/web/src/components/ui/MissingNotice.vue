<script setup lang="ts">
/**
 * What a page says when the thing it names does not exist, or the caller may not see it: the
 * gateway answers both with 404, so the words cover both. Not an error to retry.
 */
import type { RouteLocationRaw } from "vue-router";
import { RouterLink } from "vue-router";
import { button } from "styled-system/recipes";
import EmptyState from "./EmptyState.vue";
import Icon from "./Icon.vue";

const props = defineProps<{ what: string; back: RouteLocationRaw; backLabel: string }>();
</script>

<template>
	<div data-missing>
		<EmptyState icon="search">
			<template #title>There's no <code>{{ props.what }}</code>, or you can't see it.</template>
			<RouterLink :to="props.back" :class="button()">
				<Icon name="arrow-left" :size="14" /> {{ props.backLabel }}
			</RouterLink>
		</EmptyState>
	</div>
</template>
