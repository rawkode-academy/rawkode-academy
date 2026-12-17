<script setup lang="ts">
/** Sets or clears a group's image: an absolute http(s) URL the forge checks before storing. */
import { nextTick, onMounted, ref, useId } from "vue";
import { css } from "styled-system/css";
import { field } from "styled-system/recipes";
import Button from "./ds/Button.vue";
import ProblemAlert from "./ui/ProblemAlert.vue";

const props = defineProps<{
	/** The image set now, if any. */
	current?: string;
	save: (image: string | null) => Promise<unknown>;
}>();
const emit = defineEmits<{ cancel: [] }>();

const id = useId();
const url = ref(props.current ?? "");
const busy = ref(false);
const error = ref<unknown>();
const input = ref<HTMLInputElement>();

onMounted(() => nextTick(() => input.value?.focus()));

const submit = async (image: string | null) => {
	if (busy.value) return;
	busy.value = true;
	error.value = undefined;
	try {
		await props.save(image);
	} catch (cause) {
		error.value = cause;
	} finally {
		busy.value = false;
	}
};

const styles = {
	form: css({
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "sm",
		overflow: "hidden",
	}),
	body: css({ display: "grid", gap: "2", p: { base: "4", sm: "5" } }),
	label: css({ fontWeight: "medium", fontSize: "md", color: "fg.default" }),
	hint: css({ fontSize: "sm", color: "fg.muted" }),
	footer: css({
		display: "flex",
		justifyContent: "flex-end",
		gap: "2",
		px: { base: "4", sm: "5" },
		py: "3",
		borderTopWidth: "1px",
		borderColor: "border.subtle",
		bg: "bg.subtle",
	}),
};
</script>

<template>
	<form :class="styles.form" novalidate data-testid="group-image-form" @submit.prevent="submit(url.trim())" @keydown.esc="emit('cancel')">
		<div :class="styles.body">
			<label :for="id" :class="styles.label">Image URL</label>
			<input
				:id="id"
				ref="input"
				v-model="url"
				type="url"
				:class="field({ mono: true })"
				placeholder="https://example.com/logo.svg"
				autocomplete="off"
				spellcheck="false"
				:aria-describedby="`${id}-hint`"
			/>
			<p :id="`${id}-hint`" :class="styles.hint">An absolute http(s) URL, shown wherever the group is listed.</p>
			<ProblemAlert v-if="error" :error="error" compact no-retry />
		</div>
		<div :class="styles.footer">
			<Button variant="ghost" @click="emit('cancel')">Cancel</Button>
			<Button v-if="props.current" variant="danger" :loading="busy" data-testid="group-image-clear" @click="submit(null)">Remove image</Button>
			<Button type="submit" variant="solid" :loading="busy">Save image</Button>
		</div>
	</form>
</template>
