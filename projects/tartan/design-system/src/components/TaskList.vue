<script setup lang="ts">
/** What there is to do, ticked off in place. */
import { css } from "@tartan/design-system/css";
import Checkbox from "./Checkbox.vue";

export interface Task {
	id: string;
	label: string;
	done?: boolean;
	/** Where the task belongs, at the far end. */
	note?: string;
}

const model = defineModel<Task[]>({ required: true });
const props = defineProps<{ disabled?: boolean }>();
const emit = defineEmits<{ toggle: [task: Task] }>();
const set = (task: Task, done: boolean) => {
	const next = { ...task, done };
	model.value = model.value.map((t) => (t.id === task.id ? next : t));
	emit("toggle", next);
};
const styles = {
	list: css({ listStyle: "none" }),
	row: css({ display: "flex", alignItems: "flex-start", gap: "3", py: "1.75", "& > :first-child": { flex: "1", minW: "0" } }),
	note: css({ color: "fg.muted" }),
};
</script>

<template>
	<ul :class="styles.list">
		<li v-for="task in model" :key="task.id" :class="styles.row">
			<Checkbox :model-value="task.done ?? false" :label="task.label" :disabled="props.disabled" @update:model-value="(done) => set(task, done === true)" />
			<span v-if="task.note" :class="styles.note">{{ task.note }}</span>
		</li>
	</ul>
</template>
