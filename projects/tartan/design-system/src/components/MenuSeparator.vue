<script setup lang="ts">
/** A line between two groups in a Menu. */
import { menu } from "@tartan/design-system/recipes";

const styles = menu();
</script>

<template>
	<div role="separator" :class="styles.separator" />
</template>
