<script setup lang="ts">
/** A file, line by line. `selected` lights the lines the change you picked wrote. */
import { computed } from "vue";
import { code } from "@tartan/design-system/recipes";

export interface CodeLine {
	number: number;
	text: string;
	/** The change that wrote it. */
	change?: string;
	/** The line highlighted, as HTML the caller has made safe. Shown in place of `text`. */
	html?: string;
}

const props = withDefaults(defineProps<{ lines: CodeLine[]; selected?: string; wrap?: boolean; label?: string }>(), { label: "Code" });
const emit = defineEmits<{ line: [line: CodeLine] }>();
const styles = computed(() => code({ wrap: props.wrap }));
</script>

<template>
	<table :class="styles.root" :aria-label="props.label">
		<tbody>
			<tr v-for="line in props.lines" :id="`L${line.number}`" :key="line.number" :class="styles.line" :data-selected="props.selected && line.change === props.selected ? '' : undefined">
				<td :class="styles.number"><button type="button" :class="styles.action" :aria-label="`Line ${line.number}`" @click="emit('line', line)">{{ line.number }}</button></td>
				<!-- eslint-disable-next-line vue/no-v-html -- the caller makes `html` safe -->
				<td v-if="line.html !== undefined" :class="styles.text" v-html="line.html || '&#8203;'" />
				<td v-else :class="styles.text">{{ line.text || "​" }}</td>
			</tr>
		</tbody>
	</table>
</template>
