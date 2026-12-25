<script setup lang="ts">
/** A heading over some items in a Menu. */
import { menu } from "@tartan/design-system/recipes";

const styles = menu();
</script>

<template>
	<div :class="styles.label"><slot /></div>
</template>
