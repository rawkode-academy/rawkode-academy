<script setup lang="ts">
/** Facts about a thing: a name and its value, a row each. Hold Fact inside. */
import { facts } from "@tartan/design-system/recipes";
</script>

<template>
	<dl :class="facts().root"><slot /></dl>
</template>
