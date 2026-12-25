<script setup lang="ts">
/** One fact, in Facts. */
import { facts } from "@tartan/design-system/recipes";

const props = defineProps<{ name: string; value?: string }>();
const styles = facts();
</script>

<template>
	<div :class="styles.row">
		<dt :class="styles.name">{{ props.name }}</dt>
		<dd :class="styles.value"><slot>{{ props.value }}</slot></dd>
	</div>
</template>
