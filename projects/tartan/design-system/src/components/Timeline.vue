<script setup lang="ts">
/** What happened, oldest first. Hold TimelineEvent and Comment inside. */
import { timeline } from "@tartan/design-system/recipes";
</script>

<template>
	<ol :class="timeline().root"><slot /></ol>
</template>
