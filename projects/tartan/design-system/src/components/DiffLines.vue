<script setup lang="ts">
/**
 * Changes to one file. Press a line's number to write about it: the `comment` slot opens
 * under the line, and v-model:commenting holds which. Added and removed lines carry a sign as
 * well as a colour.
 */
import { code } from "@tartan/design-system/recipes";

export interface DiffLine {
	kind: "same" | "added" | "removed" | "skipped";
	/** Line numbers before and after. */
	old?: number;
	new?: number;
	/** The line, or for a skipped run what to call it: `44 lines`. */
	text: string;
	html?: string;
}

/** The line a comment is about: `R46` after the change, `L12` before it. */
const commenting = defineModel<string>("commenting");
const props = withDefaults(defineProps<{ lines: DiffLine[]; label?: string; commentable?: boolean }>(), { label: "Changes", commentable: true });
const emit = defineEmits<{ expand: [index: number] }>();
defineSlots<{ comment?(props: { line: DiffLine; close: () => void }): unknown }>();

const key = (line: DiffLine) => (line.new !== undefined ? `R${line.new}` : `L${line.old}`);
const toggle = (line: DiffLine) => (commenting.value = commenting.value === key(line) ? undefined : key(line));
const close = () => (commenting.value = undefined);
const SIGN = { same: "", added: "+", removed: "−", skipped: "" } as const;
const SAID = { same: "", added: "Added: ", removed: "Removed: ", skipped: "" } as const;
const styles = code();
</script>

<template>
	<table :class="styles.root" :aria-label="props.label">
		<colgroup><col :class="styles.number" /><col :class="styles.number" /><col :class="styles.sign" /><col /></colgroup>
		<tbody>
			<template v-for="(line, i) in props.lines" :key="i">
				<tr v-if="line.kind === 'skipped'" :class="styles.skipped">
					<td colspan="3" />
					<td><button type="button" :class="styles.expand" @click="emit('expand', i)">Show {{ line.text }}</button></td>
				</tr>
				<tr v-else :class="styles.line" :data-kind="line.kind">
					<td v-for="side in (['old', 'new'] as const)" :key="side" :class="styles.number">
						<button
							v-if="line[side] !== undefined && props.commentable && $slots.comment && (side === 'new' || line.kind === 'removed')"
							type="button"
							:class="styles.action"
							:aria-label="`Comment on line ${line[side]}`"
							:aria-expanded="commenting === key(line)"
							@click="toggle(line)"
						>{{ line[side] }}</button>
						<template v-else>{{ line[side] }}</template>
					</td>
					<td :class="styles.sign" aria-hidden="true">{{ SIGN[line.kind] }}</td>
					<!-- eslint-disable-next-line vue/no-v-html -- the caller makes `html` safe -->
					<td v-if="line.html !== undefined" :class="styles.text" v-html="line.html || '&#8203;'" />
					<td v-else :class="styles.text"><span v-if="SAID[line.kind]" class="sr-only">{{ SAID[line.kind] }}</span>{{ line.text || "​" }}</td>
				</tr>
				<tr v-if="line.kind !== 'skipped' && commenting === key(line) && $slots.comment">
					<td colspan="3" :class="styles.comment" />
					<td :class="styles.comment"><slot name="comment" :line="line" :close="close" /></td>
				</tr>
			</template>
		</tbody>
	</table>
</template>
