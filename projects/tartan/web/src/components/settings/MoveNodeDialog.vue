<script setup lang="ts">
/**
 * Gives a group or repository another address: `rename` changes its name where it is, `move`
 * takes the whole new address. What would change is shown before anything does.
 */
import { computed, ref, watch } from "vue";
import { css } from "styled-system/css";
import { Alert, Button, Dialog, Field, Input } from "../ds/index.ts";
import { client } from "../../lib/client.ts";
import { joinPath, splitPath } from "../../lib/paths.ts";
import { slugProblem } from "../../lib/slug.ts";
import type { MovePreview, NodeMove } from "../../lib/types.ts";

const props = defineProps<{ path: string; kind: "group" | "repo"; mode: "rename" | "move" }>();
const open = defineModel<boolean>("open", { default: false });
const emit = defineEmits<{ started: [move: NodeMove] }>();

const text = ref("");
const busy = ref(false);
const error = ref<string | null>(null);
const preview = ref<MovePreview | null>(null);

const place = computed(() => splitPath(props.path));
const noun = computed(() => (props.kind === "repo" ? "repository" : "group"));
const verb = computed(() => (props.mode === "rename" ? "Rename" : "Move"));
const typed = computed(() => text.value.trim().replace(/^\/+|\/+$/g, ""));
const target = computed(() => (props.mode === "rename" ? joinPath(place.value.org, typed.value) : typed.value));
const problem = computed(() => {
	const names = props.mode === "rename" ? [typed.value] : typed.value.split("/");
	return names.map(slugProblem).find(Boolean) ?? null;
});

watch(open, (now) => {
	if (!now) return;
	text.value = props.mode === "rename" ? place.value.repo : props.path;
	error.value = null;
	preview.value = null;
});
watch(target, () => {
	error.value = null;
	preview.value = null;
});

const run = async (work: () => Promise<void>) => {
	busy.value = true;
	error.value = null;
	try {
		await work();
	} catch (failure) {
		preview.value = null;
		error.value = failure instanceof Error ? failure.message : String(failure);
	} finally {
		busy.value = false;
	}
};

const submit = async () => {
	if (busy.value || target.value === props.path) return;
	if (problem.value) {
		error.value = problem.value;
		return;
	}
	const to = target.value;
	await run(async () => {
		if (!preview.value) {
			const answer = await client.previewMove(props.path, to);
			if (target.value === to) preview.value = answer;
			return;
		}
		const started = await client.startMove(props.path, to);
		open.value = false;
		emit("started", started);
	});
};

const styles = {
	body: css({ display: "grid", gap: "4", minW: 0 }),
	list: css({ display: "grid", gap: "2", maxH: "16rem", overflowY: "auto", fontFamily: "mono", fontSize: "sm" }),
	change: css({ display: "grid", overflowWrap: "anywhere" }),
	old: css({ color: "fg.muted", textDecoration: "line-through" }),
	notes: css({ display: "grid", gap: "1.5", fontSize: "sm", color: "fg.muted", overflowWrap: "anywhere" }),
	mono: css({ fontFamily: "mono", color: "fg.default" }),
};
</script>

<template>
	<Dialog v-model:open="open" :title="`${verb} ${props.path}`" size="sm" persistent>
		<template v-if="$slots.trigger" #trigger><slot name="trigger" /></template>
		<form :class="styles.body" data-testid="move-node" @submit.prevent="submit">
			<Field
				v-slot="field"
				:label="props.mode === 'rename' ? 'New name' : 'New address'"
				:help="props.mode === 'rename' ? undefined : 'Groups on the way that do not exist are created.'"
				:error="error"
			>
				<Input v-model="text" v-bind="field" mono autocomplete="off" autofocus />
			</Field>
			<template v-if="preview">
				<ul :class="styles.list" role="list" data-testid="move-changes" aria-label="Addresses that change">
					<li v-for="change in preview.changes" :key="change.from" :class="styles.change">
						<span :class="styles.old">{{ change.from }}</span>
						<span>{{ change.to }}</span>
					</li>
				</ul>
				<ul :class="styles.notes" role="list">
					<li v-if="preview.creates.length">Creates the {{ preview.creates.length === 1 ? "group" : "groups" }} <span :class="styles.mono">{{ preview.creates.join(", ") }}</span>.</li>
					<li v-if="preview.removes.length">Deletes the {{ preview.removes.length === 1 ? "group" : "groups" }} <span :class="styles.mono">{{ preview.removes.join(", ") }}</span>, which would be left empty where the {{ noun }} goes.</li>
					<li v-if="preview.builds">Waits for {{ preview.builds }} running {{ preview.builds === 1 ? "build" : "builds" }} first.</li>
				</ul>
				<Alert tone="warning" title="The old address stops working">
					Clones, bookmarks and image names that use it have to be changed. Issues, pull requests, builds, settings and access stay.
				</Alert>
			</template>
		</form>
		<template #footer="{ close }">
			<Button @click="close">Cancel</Button>
			<Button
				variant="solid"
				:loading="busy"
				:disabled="target === props.path || !typed"
				data-testid="confirm-move"
				@click="submit"
			>{{ preview ? `${verb} ${noun}` : "Check" }}</Button>
		</template>
	</Dialog>
</template>
