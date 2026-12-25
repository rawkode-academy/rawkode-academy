<script setup lang="ts">
/** Something a person said. */
import { prose, timeline } from "@tartan/design-system/recipes";
import Avatar from "./Avatar.vue";

const props = defineProps<{ author: { name: string; src?: string }; when?: string }>();
const styles = timeline();
</script>

<template>
	<li :class="styles.comment">
		<Avatar :name="props.author.name" :src="props.author.src" />
		<div style="flex: 1; min-width: 0">
			<div :class="styles.head"><span>{{ props.author.name }}</span><span v-if="props.when" :class="styles.when">{{ props.when }}</span><slot name="actions" /></div>
			<div :class="prose()"><slot /></div>
		</div>
	</li>
</template>
