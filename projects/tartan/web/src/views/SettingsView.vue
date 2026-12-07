<script setup lang="ts">
/**
 * Settings: the person's account and linked identities, their access tokens, how to sign
 * with `tt`, their sessions, and this
 * browser's own preferences (the `cue` address, the development Git host token, theme, refresh and
 * sandbox). The forge knows the browser by its session cookie; no forge credential is kept
 * here.
 */
import { computed, ref } from "vue";
import { css } from "styled-system/css";
import { field, segmented } from "styled-system/recipes";
import { Field, IconButton, Input, PalettePicker, Switch } from "../components/ds";
import IdentitySettings from "../components/settings/IdentitySettings.vue";
import { panel } from "../components/settings/panel.ts";
import SessionSettings from "../components/settings/SessionSettings.vue";
import SettingsSection from "../components/settings/SettingsSection.vue";
import SigningSettings from "../components/settings/SigningSettings.vue";
import TokenSettings from "../components/settings/TokenSettings.vue";
import Icon, { type IconName } from "../components/ui/Icon.vue";
import PageHeader from "../components/ui/PageHeader.vue";
import {
	cueRegistry,
	DEV_GIT_TOKEN,
	gatewayOrigin,
	gitTokenEnabled,
	settings,
	type ThemePreference,
} from "../lib/settings.ts";

const showGitToken = ref(false);

const origin = computed(() => gatewayOrigin());
const registry = computed(() => cueRegistry(origin.value));
const themes: { value: ThemePreference; label: string; icon: IconName }[] = [
	{ value: "system", label: "System", icon: "monitor" },
	{ value: "light", label: "Light", icon: "sun" },
	{ value: "dark", label: "Dark", icon: "moon" },
];

/** Arrow keys move between the theme options, as in any radio group. */
const stepTheme = (event: KeyboardEvent) => {
	const delta = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
	if (!delta) return;
	event.preventDefault();
	const at = themes.findIndex((t) => t.value === settings.theme);
	const next = themes[(at + delta + themes.length) % themes.length]!;
	settings.theme = next.value;
	const group = (event.currentTarget as HTMLElement | null);
	(group?.querySelector(`[data-theme-option="${next.value}"]`) as HTMLElement | null)?.focus();
};

const seg = segmented();
const styles = {
	stackRow: css({ display: "grid", gap: "3" }),
	page: css({ maxW: "6xl" }),
	inline: css({ display: "flex", gap: "2", alignItems: "center", flexWrap: "wrap" }),
	row: css({
		display: "flex",
		alignItems: { base: "flex-start", sm: "center" },
		justifyContent: "space-between",
		flexDirection: { base: "column", sm: "row" },
		gap: "3",
	}),
	rowText: css({ display: "grid", gap: "0.5", minW: 0, flex: 1 }),
	number: css({ w: "24", flexShrink: 0, fontVariantNumeric: "tabular-nums" }),
	code: css({ "& code": { fontSize: "xs" } }),
};
</script>

<template>
	<div :class="styles.page">
		<PageHeader title="Settings" description="Your account, tokens, signing and sessions, and this browser's preferences." />

		<IdentitySettings />
		<TokenSettings />
		<SigningSettings />
		<SessionSettings />

		<SettingsSection
			id="gw-title"
			title="This browser"
			description="Where the command line tools on your machine reach this forge. Kept in this browser only."
		>
			<div :class="panel.root">
				<div :class="panel.body">
					<Field label="Gateway address for cue" id="address">
						<template #label>Gateway address for <code>cue</code></template>
						<input
							id="address"
							v-model.trim="settings.gatewayAddress"
							:class="field({ mono: true })"
							:placeholder="origin"
							spellcheck="false"
							aria-describedby="address-help"
						/>
						<template #help>
							<span :class="styles.code">
								Where <code>cue</code> on your machine reaches this forge's registry. The setup steps use
								<code>CUE_REGISTRY={{ registry }}</code>.
							</span>
						</template>
					</Field>
					<div v-if="gitTokenEnabled()" data-git-token>
						<Field label="Git host token" id="git-token">
<template #default="f">
							<Input
								v-bind="f"
								v-model.trim="settings.gitToken"
								:type="showGitToken ? 'text' : 'password'"
								mono
								autocomplete="off"
							>
								<template #end>
									<IconButton
										:icon="showGitToken ? 'eye-off' : 'eye'"
										:label="showGitToken ? 'Hide the Git host token' : 'Show the Git host token'"
										:pressed="showGitToken"
										variant="ghost"
										size="xs"
										@click="showGitToken = !showGitToken"
									/>
								</template>
							</Input>
							</template>
<template #help>
								<span :class="styles.code">
									Shown in the <code>git push</code> command of a repository's setup steps; the Git host checks it,
									not the gateway. <code>scripts/dev.sh</code> configures <code>{{ DEV_GIT_TOKEN }}</code>.
								</span>
							</template>
						</Field>
					</div>
				</div>
			</div>
		</SettingsSection>

		<SettingsSection id="ui-title" title="Interface" description="How the forge looks and behaves in this browser.">
			<div :class="panel.root">
				<div :class="panel.body">
					<div :class="styles.row">
						<div :class="styles.rowText">
							<span id="theme-label" :class="panel.label">Theme</span>
							<span :class="panel.help">System follows your device's light or dark setting.</span>
						</div>
						<div :class="seg.root" role="radiogroup" aria-labelledby="theme-label" @keydown="stepTheme">
							<button
								v-for="t in themes"
								:key="t.value"
								type="button"
								role="radio"
								:class="seg.item"
								:aria-checked="settings.theme === t.value"
								:tabindex="settings.theme === t.value ? 0 : -1"
								:data-theme-option="t.value"
								@click="settings.theme = t.value"
							>
								<Icon :name="t.icon" :size="14" /> {{ t.label }}
							</button>
						</div>
					</div>
					<div :class="panel.divider" />
					<div :class="styles.stackRow">
						<div :class="styles.rowText">
							<span id="palette-label" :class="panel.label">Palette</span>
							<span :class="panel.help">Colours for every page, in light and dark. Rosé Pine unless you choose another.</span>
						</div>
						<PalettePicker v-model="settings.palette" label="Palette" data-testid="palette-picker" />
					</div>
					<div :class="panel.divider" />
					<div :class="styles.row">
						<div :class="styles.rowText">
							<label for="poll" :class="panel.label">Board refresh, in seconds</label>
							<span id="poll-help" :class="panel.help">Boards update from Issues' events, which arrive a moment after a change.</span>
						</div>
						<input
							id="poll"
							v-model.number="settings.pollSeconds"
							type="number"
							min="1"
							max="60"
							aria-describedby="poll-help"
							:class="[field(), styles.number]"
						/>
					</div>
					<div :class="panel.divider" />
					<div :class="styles.row">
						<div :class="styles.rowText">
							<label for="sandbox" :class="panel.label">Sandbox</label>
							<span id="sandbox-help" :class="[panel.help, styles.code]">
								Answer every request from sample data in this browser instead of the gateway: an org
								<code>acme</code> with a repository <code>api</code> that has Issues and Kanban. Changes last until the
								page reloads.
							</span>
						</div>
						<Switch id="sandbox" v-model="settings.sandbox" />
					</div>
				</div>
			</div>
		</SettingsSection>
	</div>
</template>
