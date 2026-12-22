<script setup lang="ts">
/**
 * A repository's settings, for forge owners: what its extensions show in `settings.repo`, and the
 * forge's own mirrors, unless the Mirrors extension took them over. Everything is configured in
 * the repository's `tartan.cue`.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { Alert, Button, Skeleton } from "../components/ds/index.ts";
import ExtSlot from "../components/ext/ExtSlot.vue";
import RepoMirrors from "../components/RepoMirrors.vue";
import SettingsSection from "../components/settings/SettingsSection.vue";
import { account, hasRight } from "../lib/account.ts";
import { inSlot } from "../lib/contributions.ts";
import { repoLocation } from "../lib/paths.ts";
import { useRepo } from "../lib/repo-context.ts";

const { org, repo, contributions } = useRepo();
const checkingAccess = computed(() => account.status === "unknown" || account.status === "loading");
const canAdmin = computed(() => hasRight("admin"));
const contributed = computed(() => inSlot(contributions.value, "settings.repo"));
const ownMirrors = computed(() => contributed.value.every((c) => c.extension !== "mirrors.tartan.rawkode.academy"));

const styles = { root: css({ maxW: "6xl" }) };
</script>

<template>
	<div :class="styles.root">
		<Skeleton v-if="checkingAccess" :rows="2" />
		<Alert
			v-else-if="!canAdmin"
			tone="info"
			title="Repository settings are for owners only"
			data-testid="repo-settings-restricted"
		>
			Mirror status and deploy keys are restricted to forge owners.
			<template #actions>
				<Button size="sm" variant="outline" :to="repoLocation(org, repo)">Back to repository</Button>
			</template>
		</Alert>
		<template v-else>
			<SettingsSection
				v-if="contributed.length"
				id="extensions"
				title="Extensions"
				description="What this repository's extensions show its owners."
			>
				<ExtSlot :org="org" :repo="repo" slot="settings.repo" />
			</SettingsSection>
			<SettingsSection
				v-if="ownMirrors"
				id="mirrors"
				title="Mirrors"
				description="Where Tartan pushes every branch and tag of this repository, and the deploy key each one needs."
			>
				<RepoMirrors :org="org" :repo="repo" />
			</SettingsSection>
		</template>
	</div>
</template>
