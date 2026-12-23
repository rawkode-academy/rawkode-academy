<script setup lang="ts">
/**
 * An `accessChanges`: who gets or loses which permission in the repository when what `ref` adds
 * to `base` lands, as the forge works it out from the configurations of the two commits. It
 * shows nothing when nobody does, or to somebody who is not signed in.
 */
import { computed } from "vue";
import { signedIn } from "../../lib/account.ts";
import { client } from "../../lib/client.ts";
import { pullCommits } from "../../lib/pulls.ts";
import { useResource } from "../../lib/resource.ts";
import type { NodeOf, UiNode } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import { UiNodeView } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"accessChanges"> }>();
const ui = useUiContext();

const difference = useResource(
	async (signal) => {
		const { ref: head, base } = props.node;
		if (!signedIn.value) return null;
		const { mergeBase } = await pullCommits(ui.org, ui.repo, { base_sha: base, head_sha: head }, signal);
		return client.accessChanges(ui.org, ui.repo, mergeBase ?? base, head, signal);
	},
	[() => props.node.ref, () => props.node.base, signedIn],
);

const named = (permissions: string[]) => (permissions.includes("*") ? "every permission" : permissions.join(", "));

const alert = computed<UiNode | null>(() => {
	if (difference.error.value) {
		return {
			t: "alert",
			tone: "warning",
			title: "Whether this changes who may do what could not be worked out",
		};
	}
	const changes = difference.data.value?.changes ?? [];
	if (changes.length === 0) return null;
	const lines = changes.map(({ name, gains, loses }) => {
		const parts = [gains.length ? `gets ${named(gains)}` : "", loses.length ? `loses ${named(loses)}` : ""];
		return `${name} ${parts.filter(Boolean).join(" and ")}`;
	});
	return {
		t: "alert",
		tone: "warning",
		title: "This changes who may do what in this repository",
		body: { t: "list", items: lines.map((text) => ({ t: "text", text })) },
	};
});
</script>

<template>
	<UiNodeView v-if="alert" :node="alert" />
</template>
