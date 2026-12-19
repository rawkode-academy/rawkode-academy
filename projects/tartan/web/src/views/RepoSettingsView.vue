<script setup lang="ts">
/**
 * A repository's settings. Mirrors are configured in the repository's `tartan.cue`; forge owners
 * can view mirror status and provision deploy keys here.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { Alert, Button, Skeleton } from "../components/ds/index.ts";
import RepoMirrors from "../components/RepoMirrors.vue";
import SettingsSection from "../components/settings/SettingsSection.vue";
import { account, hasRight } from "../lib/account.ts";
import { repoLocation } from "../lib/paths.ts";
import { useRepo } from "../lib/repo-context.ts";

const { org, repo } = useRepo();
const checkingAccess = computed(() => account.status === "unknown" || account.status === "loading");
const canAdmin = computed(() => hasRight("admin"));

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
		<SettingsSection
			v-else
			id="mirrors"
			title="Mirrors"
			description="Where Tartan pushes every branch and tag of this repository, and the deploy key each one needs."
		>
			<RepoMirrors :org="org" :repo="repo" />
		</SettingsSection>
	</div>
</template>
