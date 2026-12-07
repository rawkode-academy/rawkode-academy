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
import { badge, button, card, stepNumber } from "styled-system/recipes";
import BranchSignatures from "../components/BranchSignatures.vue";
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
import { cueRegistry, gatewayOrigin, gitHostToken } from "../lib/settings.ts";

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
watch([configured, hasCode], ([isConfigured, withCode]) => {
	setupOpen.value = !(isConfigured && withCode);
}, { immediate: true });

/** An extension's name and icon, from what it contributes (its first tab's icon). */
const nameOf = (id: string) => extensionsOf(contributions.value).find((e) => e.id === id)?.name ?? id;
const iconOf = (id: string) => iconFor(tabs(contributions.value).find((t) => t.extension === id)?.icon);
const has = (slot: string) => inSlot(contributions.value, slot).length > 0;

const cardStyles = card();
const styles = {
	grid: css({
		display: "grid",
		gridTemplateColumns: { base: "1fr", lg: "minmax(0, 1fr) 340px" },
		gap: "6",
		alignItems: "start",
	}),
	stack: css({ display: "grid", gap: "4", minW: 0 }),
	status: css({ ml: "auto" }),
	signing: css({ display: "grid", gap: "3", mb: "6", _empty: { display: "none" } }),
	lead: css({ color: "fg.muted", textWrap: "pretty" }),
	steps: css({ display: "grid", gap: "5" }),
	step: css({ display: "grid", gap: "2" }),
	stepHead: css({ display: "flex", alignItems: "center", gap: "2", fontWeight: "semibold" }),
	note: css({ color: "fg.muted", fontSize: "sm", "& code": { fontSize: "sm", bg: "bg.subtle", px: "1", borderRadius: "sm" } }),
	ext: css({
		display: "grid",
		gridTemplateColumns: "auto 1fr auto",
		alignItems: "center",
		gap: "3",
		py: "2.5",
		"& + &": { borderTopWidth: "1px", borderColor: "border.default" },
	}),
	extIcon: css({
		display: "grid",
		placeItems: "center",
		w: "8",
		h: "8",
		borderRadius: "md",
		bg: "accent.subtle",
		color: "accent.fg",
	}),
	extName: css({ fontWeight: "medium" }),
	extId: css({ fontSize: "sm", minW: 0 }),
	digest: css({ fontSize: "xs", minW: 0 }),
	empty: css({ color: "fg.muted", fontSize: "md", textWrap: "pretty" }),
	dl: css({
		display: "grid",
		gridTemplateColumns: "auto 1fr",
		gap: "2",
		columnGap: "4",
		fontSize: "md",
		"& dt": { color: "fg.muted" },
		"& dd": { fontFamily: "mono", fontSize: "sm", wordBreak: "break-all", alignSelf: "center" },
	}),
	settings: css({ display: "grid", gap: "3" }),
	settingsTitle: css({ display: "flex", alignItems: "center", gap: "2", fontSize: "lg", fontWeight: "semibold" }),
	registry: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		flexWrap: "wrap",
		p: "3",
		bg: "accent.subtle",
		borderWidth: "1px",
		borderColor: "accent.border",
		borderRadius: "md",
		fontSize: "md",
		"& code": { fontWeight: "semibold" },
	}),
};
</script>

<template>
	<div :class="styles.signing">
		<BranchSignatures :org="org" :repo="repo" />
	</div>
	<div :class="styles.grid">
		<div :class="styles.stack">
		<RepoCodeSummary :org="org" :repo="repo" @code="hasCode = $event" />
		<section :class="cardStyles.root" aria-labelledby="setup-title">
			<div :class="cardStyles.header">
				<h2 id="setup-title" :class="cardStyles.title">
					{{ configured ? "Configuration" : "Set up this repository" }}
				</h2>
				<span :class="[badge({ tone: configured ? 'success' : 'warning' }), styles.status]">
					{{ configured ? "configured" : "not configured" }}
				</span>
				<button
					v-if="configured"
					type="button"
					:class="button({ size: 'xs', variant: 'ghost' })"
					:aria-expanded="setupOpen"
					aria-controls="setup-steps"
					@click="setupOpen = !setupOpen"
				>
					{{ setupOpen ? "Hide steps" : "Show steps" }}
				</button>
			</div>
			<div v-show="setupOpen" id="setup-steps" :class="[cardStyles.body, styles.steps]">
				<p :class="styles.lead">
					Extensions are installed by the repository's committed CUE. The forge evaluates the root
					package <code>tartan</code> exactly as <code>cue export</code> does, against its own
					registry, so what you check locally is what the forge applies.
				</p>
				<div :class="styles.registry">
					<Icon name="terminal" />
					<span>Point <code>cue</code> at this forge:</span>
					<code>CUE_REGISTRY={{ registry }}</code>
				</div>
				<div :class="styles.step">
					<div :class="styles.stepHead"><span :class="stepNumber()">1</span> Declare the module and its dependencies</div>
					<CodeBlock filename="cue.mod/module.cue" :code="moduleCue(org, repo)" />
				</div>
				<div :class="styles.step">
					<div :class="styles.stepHead"><span :class="stepNumber()">2</span> Install Issues and a Kanban board</div>
					<CodeBlock filename="tartan.cue" :code="tartanCue()" />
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
			<h2 id="repo-settings-title" :class="styles.settingsTitle"><Icon name="settings" /> Repository settings</h2>
			<ExtSlot :org="org" :repo="repo" slot="settings.repo" />
		</section>
		</div>

		<div :class="styles.stack">
			<section :class="cardStyles.root" aria-labelledby="ext-title">
				<div :class="cardStyles.header">
					<h2 id="ext-title" :class="cardStyles.title">Installed extensions</h2>
					<button
						type="button"
						:class="button({ size: 'xs', variant: 'ghost' })"
						aria-label="Refresh extensions"
						@click="refreshExtensions()"
					>
						<Icon name="refresh" :size="14" />
					</button>
				</div>
				<div :class="cardStyles.body">
					<ProblemAlert v-if="extensions.error.value" :error="extensions.error.value" compact @retry="refreshExtensions()" />
					<Skeleton v-else-if="!extensions.data.value" :rows="2" />
					<p v-else-if="extensions.data.value.length === 0" :class="styles.empty">
						None yet. Push a <code>tartan.cue</code> that installs extensions, then refresh.
					</p>
					<template v-else>
						<div v-for="ext in extensions.data.value" :key="ext.installation_id" :class="styles.ext">
							<span :class="styles.extIcon"><Icon :name="iconOf(ext.extension_id)" /></span>
							<div>
								<div :class="styles.extName">{{ nameOf(ext.extension_id) }}</div>
								<div :class="styles.extId"><Id :value="ext.extension_id" muted /></div>
								<div :class="styles.digest"><Id :value="ext.digest" :chars="19" muted /></div>
							</div>
							<span :class="badge({ tone: 'muted' })" data-numeric>v{{ ext.version }}</span>
						</div>
					</template>
				</div>
			</section>

			<ExtSlot v-if="has('repo.overview.widget')" :org="org" :repo="repo" slot="repo.overview.widget" />
			<ExtSlot v-if="has('repo.sidebar')" :org="org" :repo="repo" slot="repo.sidebar" />

			<section v-if="info.data.value" :class="cardStyles.root" aria-labelledby="details-title">
				<div :class="cardStyles.header"><h2 id="details-title" :class="cardStyles.title">Details</h2></div>
				<dl :class="[cardStyles.body, styles.dl]">
					<dt>Path</dt><dd>{{ info.data.value.org_slug }}/{{ info.data.value.slug }}</dd>
					<dt>Actor</dt><dd><Id :value="info.data.value.id" /></dd>
					<dt>Pool</dt><dd>{{ info.data.value.hosted_in ?? "default" }}</dd>
				</dl>
			</section>
		</div>
	</div>
</template>
