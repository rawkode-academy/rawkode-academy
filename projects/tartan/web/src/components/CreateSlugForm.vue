<script setup lang="ts">
/** A one-field form for naming a new org or repository, checked against the forge's slug rule. */
import { computed, nextTick, onMounted, ref, useId } from "vue";
import { css } from "styled-system/css";
import { field } from "styled-system/recipes";
import { slugProblem } from "../lib/slug.ts";
import { Button } from "./ds/index.ts";
import ProblemAlert from "./ui/ProblemAlert.vue";

const props = defineProps<{
	label: string;
	placeholder: string;
	submit: string;
	create: (slug: string) => Promise<unknown>;
	/** Where the new node goes, shown before the name, such as `acme/`. */
	prefix?: string;
}>();
const emit = defineEmits<{ cancel: [] }>();

const id = useId();
const slug = ref("");
const touched = ref(false);
const busy = ref(false);
const error = ref<unknown>();
const input = ref<HTMLInputElement>();

const problem = computed(() => slugProblem(slug.value));

onMounted(() => nextTick(() => input.value?.focus()));

const onSubmit = async () => {
	touched.value = true;
	if (problem.value || busy.value) return;
	busy.value = true;
	error.value = undefined;
	try {
		await props.create(slug.value);
		slug.value = "";
		touched.value = false;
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
	control: css({
		display: "flex",
		alignItems: "stretch",
		w: "full",
		"&:has([data-prefix]) input": { borderTopLeftRadius: "0", borderBottomLeftRadius: "0" },
	}),
	prefix: css({
		display: "inline-flex",
		alignItems: "center",
		px: "3",
		fontFamily: "mono",
		fontSize: "sm",
		color: "fg.muted",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderRightWidth: "0",
		borderColor: "border.default",
		borderLeftRadius: "md",
		whiteSpace: "nowrap",
		maxW: "50%",
		overflow: "hidden",
		textOverflow: "ellipsis",
	}),
	hint: css({ fontSize: "sm", color: "fg.muted" }),
	err: css({ fontSize: "sm", color: "danger.fg" }),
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
	<form :class="styles.form" novalidate @submit.prevent="onSubmit" @keydown.esc="emit('cancel')">
		<div :class="styles.body">
			<label :for="id" :class="styles.label">{{ props.label }}</label>
			<div :class="styles.control">
				<span v-if="props.prefix" :class="styles.prefix" data-prefix aria-hidden="true">{{ props.prefix }}</span>
				<input
					:id="id"
					ref="input"
					v-model.trim="slug"
					:class="field({ mono: true })"
					:placeholder="props.placeholder"
					autocomplete="off"
					autocapitalize="off"
					spellcheck="false"
					:aria-invalid="touched && !!problem"
					:aria-describedby="`${id}-hint`"
					@blur="touched = slug.length > 0"
				/>
			</div>
			<p v-if="touched && problem" :id="`${id}-hint`" :class="styles.err" role="alert">{{ problem }}</p>
			<p v-else :id="`${id}-hint`" :class="styles.hint">Lowercase letters, digits and -, up to 64 characters.</p>
			<ProblemAlert v-if="error" :error="error" compact no-retry />
		</div>
		<div :class="styles.footer">
			<Button variant="ghost" @click="emit('cancel')">Cancel</Button>
			<Button type="submit" variant="solid" icon="plus" :loading="busy">{{ props.submit }}</Button>
		</div>
	</form>
</template>
