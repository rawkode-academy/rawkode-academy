<script setup lang="ts">
/**
 * An extension page shown in a dialog over the current page (a `link` with `dialog`, such as
 * Issues' New issue). The page is rendered as it would be at its address, with the prop
 * `dialog: true` so it can leave out what only a full page needs (a link back). Going
 * anywhere closes it, as an action result's `navigate` does once something is made.
 */
import { computed, onBeforeUnmount, watch } from "vue";
import { useRouter } from "vue-router";
import { css } from "styled-system/css";
import { registry } from "../../lib/client.ts";
import { matchPage, resolveAlias } from "../../lib/contributions.ts";
import { closePageDialog, pageDialog } from "../../lib/page-dialog.ts";
import { orgParam, scopeOf } from "../../lib/paths.ts";
import { Dialog } from "../ds";
import ExtView from "./ExtView.vue";

const router = useRouter();

/** The page the dialog's path names, in the repository it names. */
const target = computed(() => {
	if (!pageDialog.path) return null;
	const resolved = router.resolve(pageDialog.path);
	const params = resolved.params;
	if (typeof params.repo !== "string") return null;
	const org = orgParam(params);
	// A project's page reaches the project's installations.
	const repo = scopeOf(params.repo, typeof params.project === "string" ? params.project : null);
	const all = registry.get(org, repo);
	const extension = typeof params.ext === "string"
		? params.ext
		: typeof params.alias === "string"
		? resolveAlias(all, params.alias)
		: null;
	if (!extension) return null;
	const raw = params.rest;
	const rest = (Array.isArray(raw) ? raw : raw ? [raw] : []).join("/");
	const match = matchPage(all, extension, rest);
	return match ? { org, repo, rest, contribution: match.contribution } : null;
});

// A path that names no page is followed instead.
watch(
	() => pageDialog.path,
	(path) => {
		if (path && !target.value) {
			closePageDialog();
			void router.push(path);
		}
	},
);
// Going anywhere closes it, also to the page behind it.
onBeforeUnmount(router.afterEach(() => closePageDialog()));

const open = computed({
	get: () => !!target.value,
	set: (value: boolean) => {
		if (!value) closePageDialog();
	},
});
const view = computed(() => ({ route: target.value?.rest ?? "" }));

const styles = { body: css({ display: "grid" }) };
</script>

<template>
	<Dialog v-model:open="open" :title="pageDialog.title" size="xl">
		<div v-if="target" :class="styles.body" data-page-dialog>
			<ExtView
				:key="pageDialog.path ?? ''"
				:org="target.org"
				:repo="target.repo"
				:contribution="target.contribution"
				:view="view"
				:initial-props="{ dialog: true }"
			/>
		</div>
	</Dialog>
</template>
