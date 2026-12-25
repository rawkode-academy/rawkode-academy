<script setup lang="ts">
/** Something that happened, and when. */
import { timeline } from "@tartan/design-system/recipes";

const props = defineProps<{ when?: string }>();
const styles = timeline();
</script>

<template>
	<li :class="styles.event"><span :class="styles.what"><slot /></span><span v-if="props.when" :class="styles.when">{{ props.when }}</span></li>
</template>
