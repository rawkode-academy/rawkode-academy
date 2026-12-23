<script setup lang="ts">
/** What owners can do to a group or repository itself: rename it, move it and delete it. */
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useRouter } from "vue-router";
import { css } from "styled-system/css";
import { Alert, Button } from "../ds/index.ts";
import CopyButton from "../ui/CopyButton.vue";
import DeleteNodeDialog from "../DeleteNodeDialog.vue";
import MoveNodeDialog from "./MoveNodeDialog.vue";
import SettingsSection from "./SettingsSection.vue";
import { panel } from "./panel.ts";
import { client } from "../../lib/client.ts";
import { repoParams, splitPath } from "../../lib/paths.ts";
import { notify } from "../../lib/toast.ts";
import { treeNav } from "../../lib/tree-nav.ts";
import type { NodeMove } from "../../lib/types.ts";

const props = defineProps<{ path: string; kind: "group" | "repo"; id?: string; empty?: boolean }>();
const router = useRouter();

const POLL_MS = 1000;
const noun = computed(() => (props.kind === "repo" ? "repository" : "group"));
const renaming = ref(false);
const moving = ref(false);
const deleting = ref(false);
const cancelling = ref(false);
/** The move this node is in, until it ends. */
const move = ref<NodeMove | null>(null);

let timer: ReturnType<typeof setTimeout> | undefined;
let watched = 0;
const stop = () => {
	watched += 1;
	clearTimeout(timer);
};
onBeforeUnmount(stop);

const settle = async (ended: NodeMove) => {
	move.value = null;
	if (ended.state !== "done") {
		notify(`${ended.from} stays where it is`, "success");
		return;
	}
	treeNav.reset();
	notify(`${ended.from} is now ${ended.to}`, "success");
	const { org, repo } = splitPath(ended.to);
	await router.replace({ name: "repo-settings", params: repoParams(org, repo) });
};

const follow = (started: NodeMove) => {
	stop();
	const mine = watched;
	move.value = started;
	const poll = async () => {
		try {
			const now = await client.getMove(started.id);
			if (mine !== watched) return;
			if (now.state === "done" || now.state === "cancelled") return void (await settle(now));
			move.value = now;
		} catch {
			// The forge may be restarting; the move goes on by itself.
			if (mine !== watched) return;
		}
		timer = setTimeout(poll, POLL_MS);
	};
	timer = setTimeout(poll, POLL_MS);
};

// Somebody may have started one before this page was opened.
watch(
	() => props.path,
	async (path) => {
		stop();
		const mine = watched;
		move.value = null;
		try {
			const active = await client.activeMove();
			if (mine === watched && active?.from === path) follow(active);
		} catch {
			// The page works without it, and starting another move says what is wrong.
		}
	},
	{ immediate: true },
);

const cancel = async () => {
	if (!move.value) return;
	cancelling.value = true;
	try {
		follow(await client.cancelMove(move.value.id));
	} catch (failure) {
		notify(failure instanceof Error ? failure.message : String(failure), "danger");
	} finally {
		cancelling.value = false;
	}
};

const status = computed(() => {
	const now = move.value;
	if (!now) return "";
	if (now.state === "cancelling") return "Calling it off.";
	if (now.state === "moving") return "Addresses are changing.";
	if (now.builds) return `Waiting for ${now.builds} running ${now.builds === 1 ? "build" : "builds"}. New builds start afterwards.`;
	return "Getting ready.";
});
const cancellable = computed(() => move.value?.state === "starting" || move.value?.state === "waiting");

const styles = {
	row: css({ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "3", minW: 0, p: { base: "4", sm: "5" } }),
	text: css({ flex: "1 1 14rem", minW: 0, display: "grid", gap: "0.5" }),
	value: css({ fontFamily: "mono", overflowWrap: "anywhere" }),
	hint: css({ fontSize: "sm", color: "fg.muted" }),
};
</script>

<template>
	<SettingsSection id="address" title="Address" :description="`Where this ${noun} is. Everything it holds goes with it.`">
		<Alert v-if="move" tone="info" :title="`Moving to ${move.to}`" data-testid="move-status">
			{{ status }}
			<template v-if="move.error"> The last attempt failed and is repeated: {{ move.error }}</template>
			<template v-if="cancellable" #actions>
				<Button size="sm" variant="outline" :loading="cancelling" data-testid="cancel-move" @click="cancel">Cancel</Button>
			</template>
		</Alert>
		<div :class="[panel.root, styles.row]">
			<div :class="styles.text">
				<span :class="styles.value">{{ props.path }}</span>
				<span :class="styles.hint">{{ props.kind === "repo" ? "Clones and image names use this address." : "Every address below this group starts with it." }}</span>
			</div>
			<div :class="panel.actions">
				<MoveNodeDialog v-model:open="renaming" :path="props.path" :kind="props.kind" mode="rename" @started="follow">
					<template #trigger><Button size="sm" variant="outline" :disabled="!!move" data-testid="rename-node">Rename</Button></template>
				</MoveNodeDialog>
				<MoveNodeDialog v-model:open="moving" :path="props.path" :kind="props.kind" mode="move" @started="follow">
					<template #trigger><Button size="sm" variant="outline" :disabled="!!move" data-testid="move-node-button">Move</Button></template>
				</MoveNodeDialog>
			</div>
		</div>
		<div v-if="props.id" :class="[panel.root, styles.row]">
			<div :class="styles.text">
				<span :class="styles.value" data-testid="node-id">{{ props.id }}</span>
				<span :class="styles.hint">Its id, which never changes.</span>
			</div>
			<CopyButton :text="props.id" label="Copy the id" />
		</div>
	</SettingsSection>
	<SettingsSection id="delete" title="Delete" :description="`Deletes this ${noun} for good.`">
		<div :class="[panel.root, styles.row]">
			<div :class="styles.text">
				<span v-if="props.kind === 'repo'">Its Git history goes, and everything its extensions hold.</span>
				<span v-else-if="props.empty">The group is empty, so it can be deleted.</span>
				<span v-else>Only an empty group can be deleted. Move or delete what it holds first.</span>
			</div>
			<DeleteNodeDialog v-if="props.kind === 'repo' || props.empty" v-model:open="deleting" :path="props.path" :kind="props.kind">
				<template #trigger>
					<Button size="sm" variant="danger" icon="trash" :disabled="!!move" :data-testid="`delete-${props.kind}`">Delete {{ noun }}</Button>
				</template>
			</DeleteNodeDialog>
		</div>
	</SettingsSection>
</template>
