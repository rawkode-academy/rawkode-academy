<script setup lang="ts">
/**
 * Deletes a repository, or an empty group, once the owner types its path again. A repository
 * goes with its Git history and its extensions' data, so the dialog says so and cannot be
 * confirmed by a stray click.
 */
import { computed, ref, watch } from "vue";
import { useRouter } from "vue-router";
import { css } from "styled-system/css";
import { Alert, Button, Dialog, Field, Input } from "./ds/index.ts";
import { client } from "../lib/client.ts";
import { nodeLocation } from "../lib/paths.ts";
import { notify } from "../lib/toast.ts";
import { treeNav } from "../lib/tree-nav.ts";

const props = defineProps<{ path: string; kind: "group" | "repo" }>();
const open = defineModel<boolean>("open", { default: false });
const router = useRouter();

const typed = ref("");
const busy = ref(false);
const error = ref<string | null>(null);
watch(open, (now) => {
	if (now) {
		typed.value = "";
		error.value = null;
	}
});

const noun = computed(() => (props.kind === "repo" ? "repository" : "group"));
const matches = computed(() => typed.value.trim() === props.path);
const parent = computed(() => props.path.split("/").slice(0, -1).join("/"));

const remove = async () => {
	if (!matches.value || busy.value) return;
	busy.value = true;
	error.value = null;
	try {
		await client.deleteNode(props.path);
		open.value = false;
		treeNav.invalidate(parent.value);
		notify(`Deleted ${props.path}`, "success");
		await router.push(parent.value ? nodeLocation(parent.value) : "/");
	} catch (failure) {
		error.value = failure instanceof Error ? failure.message : String(failure);
	} finally {
		busy.value = false;
	}
};

const styles = {
	body: css({ display: "grid", gap: "4" }),
	path: css({ fontFamily: "mono", fontWeight: "semibold", overflowWrap: "anywhere" }),
};
</script>

<template>
	<Dialog v-model:open="open" :title="`Delete ${props.path}?`" size="sm" persistent>
		<template v-if="$slots.trigger" #trigger><slot name="trigger" /></template>
		<form :class="styles.body" data-testid="delete-node" @submit.prevent="remove">
			<Alert tone="danger" title="This cannot be undone">
				<template v-if="props.kind === 'repo'">
					The repository's Git history goes, and so does everything its extensions hold, such as issues and boards.
					Its path becomes free for a new repository.
				</template>
				<template v-else>The group is empty; its path becomes free.</template>
			</Alert>
			<Field v-slot="field" :label="`Type ${props.path} to confirm`" :error="error">
				<Input v-model="typed" v-bind="field" :placeholder="props.path" mono autocomplete="off" autofocus />
			</Field>
		</form>
		<template #footer="{ close }">
			<Button @click="close">Keep it</Button>
			<Button variant="dangerSolid" icon="trash" :loading="busy" :disabled="!matches" data-testid="confirm-delete" @click="remove">
				Delete {{ noun }}
			</Button>
		</template>
	</Dialog>
</template>
