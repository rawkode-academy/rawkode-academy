<script setup lang="ts">
import { PageTitle } from "@tartan/design-system";
defineProps<{ title: string; description?: string }>();
</script>

<template>
	<PageTitle :title="title" :summary="description">
		<template v-if="$slots.leading" #icon><slot name="leading" /></template>
		<template v-if="$slots.eyebrow" #title><slot name="eyebrow" />{{ title }}</template>
		<template v-if="$slots.description" #default><slot name="description" /></template>
		<template v-if="$slots.actions" #actions><slot name="actions" /></template>
	</PageTitle>
</template>
