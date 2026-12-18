<script setup lang="ts">
/**
 * A repository's overview: its installed extensions, what they contribute here (overview
 * widgets, sidebar entries and, for admins, settings sections), and the files and commands
 * that configure it. Extensions are installed only by the repository's committed CUE, so the
 * onboarding shows what to commit rather than offering an install button.
 */
import { computed, ref, watch } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { button, card, stepNumber } from "styled-system/recipes";
import BranchSignatures, { type SignatureSources } from "../components/BranchSignatures.vue";
import RepoMirrors from "../components/RepoMirrors.vue";
import { Badge, IconButton } from "../components/ds/index.ts";
import CodeBlock from "../components/ui/CodeBlock.vue";
import Icon from "../components/ui/Icon.vue";
import Id from "../components/ui/Id.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import ExtSlot from "../components/ext/ExtSlot.vue";
import RepoCodeSummary from "../components/code/RepoCodeSummary.vue";
import { extensionsOf, inSlot, tabs } from "../lib/contributions.ts";
import { iconFor } from "../lib/icons.ts";
import { moduleCue, pushCommands, tartanCue } from "../lib/onboarding.ts";
import { useRepo } from "../lib/repo-context.ts";
import { client } from "../lib/client.ts";
import { useResource, type Resource } from "../lib/resource.ts";
import type { Refs } from "../lib/code.ts";
import type { ConfigStatus } from "../lib/types.ts";
import { cueRegistry, gatewayOrigin, gitHostToken, settings } from "../lib/settings.ts";

const props = defineProps<{ config: Resource<ConfigStatus>; refs: Resource<Refs> }>();
const { org, repo, info, extensions, contributions, refreshExtensions } = useRepo();

const registry = computed(() => cueRegistry(gatewayOrigin()));
const commands = computed(() =>
	pushCommands({
		cloneUrl: info.data.value?.clone_url ?? `<clone URL of ${org.value}/${repo.value}>`,
		repo: repo.value,
		registry: registry.value,
		gitToken: gitHostToken(),
	})
);
const configured = computed(() => (extensions.data.value?.length ?? 0) > 0);

/** Whether the repository has code to show; the setup steps fold away once it is configured. */
const hasCode = ref(false);
const setupOpen = ref(true);
const includeDelivery = ref(false);
watch([org, repo], () => { includeDelivery.value = false; });
watch([configured, hasCode], ([isConfigured, withCode]) => {
	setupOpen.value = !(isConfigured && withCode);
}, { immediate: true });

/** An extension's name and icon, from what it contributes (its first tab's icon). */
const nameOf = (id: string) => extensionsOf(contributions.value).find((e) => e.id === id)?.name ?? id;
const iconOf = (id: string) => iconFor(tabs(contributions.value).find((t) => t.extension === id)?.icon);
const has = (slot: string) => inSlot(contributions.value, slot).length > 0;

const signatures: SignatureSources = (() => {
	const watched = [org, repo, () => settings.sandbox];
	return {
		branches: useResource((signal) => client.branchSignatures(org.value, repo.value, signal), watched),
		config: props.config,
	};
})();

const cardStyles = card();
const styles = {
	notices: css({ display: "grid", gap: "3", mb: "6", _empty: { display: "none" } }),
	grid: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", lg: "minmax(0, 1fr) 300px", xl: "minmax(0, 1fr) 320px" },
		columnGap: { base: "6", xl: "10" },
		rowGap: "8",
		alignItems: "start",
	}),
	main: css({ display: "grid", gap: "6", minW: 0 }),
	side: css({
		display: "grid",
		minW: 0,
		"& > *": { py: "5", borderTopWidth: "1px", borderColor: "border.subtle" },
		"& > *:first-child": { pt: { base: "5", lg: "0" }, borderTopWidth: { base: "1px", lg: "0" } },
	}),
	section: css({ display: "grid", gap: "1" }),
	sectionHead: css({ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "2", mb: "1", minH: "6" }),
	sectionTitle: css({ display: "flex", alignItems: "center", gap: "2", fontSize: "md", fontWeight: "semibold", color: "fg.default" }),
	count: css({ color: "fg.subtle", fontWeight: "normal", fontSize: "sm", fontVariantNumeric: "tabular-nums" }),
	status: css({ ml: "auto" }),
	lead: css({ color: "fg.muted", textWrap: "pretty", "& code": { fontFamily: "mono", fontSize: "sm", bg: "bg.subtle", px: "1", borderRadius: "sm" } }),
	steps: css({ display: "grid", gap: "6" }),
	step: css({ display: "grid", gap: "2.5" }),
	stepHead: css({ display: "flex", alignItems: "center", gap: "2.5", fontWeight: "semibold", "& code": { fontFamily: "mono", fontSize: "sm" } }),
	note: css({ color: "fg.muted", fontSize: "sm", "& code": { fontFamily: "mono", fontSize: "sm", bg: "bg.subtle", px: "1", borderRadius: "sm" } }),
	ext: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr) auto",
		alignItems: "center",
		gap: "3",
		py: "2",
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
	}),
	extIcon: css({
		display: "grid",
		placeItems: "center",
		w: "7",
		h: "7",
		borderRadius: "md",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.subtle",
		color: "fg.muted",
	}),
	extText: css({ display: "grid", minW: 0 }),
	extName: css({ fontWeight: "medium", fontSize: "md", lineHeight: "tight" }),
	extId: css({ fontSize: "xs", minW: 0, color: "fg.subtle", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	empty: css({ color: "fg.muted", fontSize: "sm", textWrap: "pretty", "& code": { fontFamily: "mono" } }),
	dl: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr)",
		rowGap: "2",
		columnGap: "4",
		fontSize: "md",
		"& dt": { color: "fg.muted" },
		"& dd": { fontFamily: "mono", fontSize: "sm", color: "fg.default", minW: 0, overflowWrap: "anywhere", alignSelf: "center", textAlign: "right" },
	}),
	settings: css({ display: "grid", gap: "3" }),
	settingsTitle: css({ display: "flex", alignItems: "center", gap: "2", fontSize: "md", fontWeight: "semibold", color: "fg.default", "& svg": { color: "fg.muted" } }),
	registry: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		flexWrap: "wrap",
		px: "3",
		py: "2.5",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.subtle",
		borderRadius: "md",
		fontSize: "md",
		color: "fg.muted",
		"& svg": { color: "fg.subtle" },
		"& code": { fontFamily: "mono", fontSize: "sm", fontWeight: "medium", color: "fg.default" },
	}),
};
</script>

<template>
	<div :class="styles.notices">
		<BranchSignatures :org="org" :repo="repo" part="notices" :sources="signatures" />
	</div>
	<div :class="styles.grid">
		<div :class="styles.main">
			<RepoCodeSummary :org="org" :repo="repo" :refs="props.refs" @code="hasCode = $event" />
			<section :class="cardStyles.root" aria-labelledby="setup-title">
				<div :class="cardStyles.header">
					<h2 id="setup-title" :class="cardStyles.title">
						<Icon name="settings" :size="15" />
						{{ configured ? "Configuration" : "Set up this repository" }}
					</h2>
					<Badge :class="styles.status" :tone="configured ? 'success' : 'warning'" dot>
						{{ configured ? "configured" : "not configured" }}
					</Badge>
					<button
						v-if="configured"
						type="button"
						:class="button({ size: 'xs', variant: 'ghost' })"
						:aria-expanded="setupOpen"
						aria-controls="setup-steps"
						@click="setupOpen = !setupOpen"
					>
						{{ setupOpen ? "Hide steps" : "Show steps" }}
						<Icon :name="setupOpen ? 'chevron-up' : 'chevron-down'" :size="12" />
					</button>
				</div>
				<div v-show="setupOpen" id="setup-steps" :class="[cardStyles.body, styles.steps]">
					<p :class="styles.lead">
						Extensions are installed by the repository's committed CUE. The forge evaluates the root
						package <code>tartan</code> exactly as <code>cue export</code> does, against its own
						registry, so what you check locally is what the forge applies.
					</p>
					<div :class="styles.registry">
						<Icon name="terminal" :size="15" />
						<span>Point <code>cue</code> at this forge:</span>
						<code>CUE_REGISTRY={{ registry }}</code>
					</div>
					<div :class="styles.step">
						<div :class="styles.stepHead"><span :class="stepNumber()">1</span> Declare the module and its dependencies</div>
						<CodeBlock filename="cue.mod/module.cue" :code="moduleCue(org, repo)" />
					</div>
					<div :class="styles.step">
						<div :class="styles.stepHead"><span :class="stepNumber()">2</span> Install Issues and a Kanban board</div>
						<label :class="styles.stepHead">
							<input v-model="includeDelivery" type="checkbox" />
							Include Reviews and Delivery
						</label>
						<p v-if="includeDelivery" :class="styles.note">
							Claim issues, review pushed commits and track release results. Your forge must offer both extensions.
						</p>
						<CodeBlock filename="tartan.cue" :code="tartanCue(includeDelivery)" />
						<p :class="styles.note">
							A board's <code>columns</code> must be one of Issues' select properties, so a typo fails
							<code>cue export</code> before it reaches the forge.
						</p>
					</div>
					<div :class="styles.step">
						<div :class="styles.stepHead"><span :class="stepNumber()">3</span> Check it and push to <code>main</code></div>
						<CodeBlock language="shell" :code="commands" />
						<p :class="styles.note">
							<template v-if="gitHostToken()">
								The push uses the Git host token from <RouterLink :to="{ name: 'settings' }">Settings</RouterLink>.
							</template>
							Extensions appear here a moment after the push, once the forge has applied the configuration.
						</p>
					</div>
				</div>
			</section>

			<section v-if="has('settings.repo')" :class="styles.settings" aria-labelledby="repo-settings-title">
				<h2 id="repo-settings-title" :class="styles.settingsTitle"><Icon name="settings" :size="15" /> Repository settings</h2>
				<ExtSlot :org="org" :repo="repo" slot="settings.repo" />
			</section>
		</div>

		<aside :class="styles.side" aria-label="About this repository">
			<section v-if="info.data.value" :class="styles.section" aria-labelledby="details-title">
				<div :class="styles.sectionHead"><h2 id="details-title" :class="styles.sectionTitle">About</h2></div>
				<dl :class="styles.dl">
					<dt>Path</dt><dd>{{ info.data.value.org_slug }}/{{ info.data.value.slug }}</dd>
					<dt>Actor</dt><dd><Id :value="info.data.value.id" /></dd>
					<dt>Pool</dt><dd>{{ info.data.value.hosted_in ?? "default" }}</dd>
				</dl>
			</section>

			<BranchSignatures :org="org" :repo="repo" part="branches" :sources="signatures" />

			<RepoMirrors :org="org" :repo="repo" />

			<section :class="styles.section" aria-labelledby="ext-title">
				<div :class="styles.sectionHead">
					<h2 id="ext-title" :class="styles.sectionTitle">
						Extensions
						<span v-if="extensions.data.value?.length" :class="styles.count" data-numeric>{{ extensions.data.value.length }}</span>
					</h2>
					<IconButton icon="refresh" label="Refresh extensions" size="xs" @click="refreshExtensions()" />
				</div>
				<ProblemAlert v-if="extensions.error.value" :error="extensions.error.value" compact @retry="refreshExtensions()" />
				<Skeleton v-else-if="!extensions.data.value" :rows="2" />
				<p v-else-if="extensions.data.value.length === 0" :class="styles.empty">
					None yet. Push a <code>tartan.cue</code> that installs extensions, then refresh.
				</p>
				<div v-else>
					<div v-for="ext in extensions.data.value" :key="ext.installation_id" :class="styles.ext">
						<span :class="styles.extIcon"><Icon :name="iconOf(ext.extension_id)" :size="15" /></span>
						<div :class="styles.extText">
							<span :class="styles.extName">{{ nameOf(ext.extension_id) }}</span>
							<span :class="styles.extId"><Id :value="ext.extension_id" muted /></span>
						</div>
						<Badge tone="muted" :title="ext.digest" data-numeric>v{{ ext.version }}</Badge>
					</div>
				</div>
			</section>

			<ExtSlot v-if="has('repo.overview.widget')" :org="org" :repo="repo" slot="repo.overview.widget" />
			<ExtSlot v-if="has('repo.sidebar')" :org="org" :repo="repo" slot="repo.sidebar" />
		</aside>
	</div>
</template>
