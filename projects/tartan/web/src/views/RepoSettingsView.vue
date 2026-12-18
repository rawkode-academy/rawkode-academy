<script setup lang="ts">
/**
 * A repository's settings. Everything here is configured in the repository's `tartan.cue`, so
 * the page shows what the forge made from it (such as a mirror's deploy key), never a form.
 */
import { css } from "styled-system/css";
import RepoMirrors from "../components/RepoMirrors.vue";
import SettingsSection from "../components/settings/SettingsSection.vue";
import { useRepo } from "../lib/repo-context.ts";

const { org, repo } = useRepo();

const styles = { root: css({ maxW: "6xl" }) };
</script>

<template>
	<div :class="styles.root">
		<SettingsSection
			id="mirrors"
			title="Mirrors"
			description="Where Tartan pushes every branch and tag of this repository, and the deploy key each one needs."
		>
			<RepoMirrors :org="org" :repo="repo" />
		</SettingsSection>
	</div>
</template>
