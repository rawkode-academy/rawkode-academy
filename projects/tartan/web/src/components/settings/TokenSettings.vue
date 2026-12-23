<script setup lang="ts">
/**
 * Access tokens for scripts and agents (design D5): create, list and revoke. A new token's
 * `tartan_pat_` secret is shown once, in a dialog with a copy button; the forge keeps only its
 * hash, and closing the dialog forgets it here too. A token's rights are its scopes
 * intersected with the person's, so a person who may only read is offered only `read`.
 */
import { computed, reactive, ref, useId } from "vue";
import { css } from "styled-system/css";
import { field } from "styled-system/recipes";
import { Alert, Badge, Button, Checkbox, Field, Input } from "../ds";
import { hasRight } from "../../lib/account.ts";
import { client } from "../../lib/client.ts";
import { useResource } from "../../lib/resource.ts";
import { settings } from "../../lib/settings.ts";
import { absoluteTime, relativeTime } from "../../lib/time.ts";
import { notify } from "../../lib/toast.ts";
import type { NewToken, TokenScope } from "../../lib/types.ts";
import CopyButton from "../ui/CopyButton.vue";
import Icon from "../ui/Icon.vue";
import { panel } from "./panel.ts";
import SettingsSection from "./SettingsSection.vue";
import ProblemAlert from "../ui/ProblemAlert.vue";
import Skeleton from "../ui/Skeleton.vue";

const id = useId();
const tokens = useResource((signal) => client.tokens(signal), [() => settings.sandbox]);

/** The scopes this person may usefully give a token: some repository may let them write. */
const offered = computed<TokenScope[]>(() => (hasRight("admin") ? ["read", "write", "admin"] : ["read", "write"]));

const draft = reactive({ name: "", scopes: ["read"] as TokenScope[], repos: "", days: 30 });
const creating = ref(false);
const createError = ref<unknown>();
/** The secret of the token just created, until its dialog closes. */
const created = ref<NewToken | null>(null);

const create = async () => {
	if (creating.value) return;
	creating.value = true;
	createError.value = undefined;
	try {
		const repos = draft.repos.split(/[\s,]+/).map((r) => r.trim()).filter(Boolean);
		created.value = await client.createToken({
			name: draft.name.trim(),
			scopes: draft.scopes.filter((s) => offered.value.includes(s)),
			repos: repos.length ? repos : null,
			expires_in_days: draft.days,
		});
		draft.name = "";
		draft.repos = "";
		await tokens.reload({ quiet: true });
	} catch (cause) {
		createError.value = cause;
	} finally {
		creating.value = false;
	}
};

const closeSecret = () => {
	created.value = null;
};

const revoke = async (tokenId: string, name: string) => {
	try {
		await client.revokeToken(tokenId);
		notify(`Revoked ${name}`, "success");
		await tokens.reload({ quiet: true });
	} catch (cause) {
		notify(cause instanceof Error ? cause.message : String(cause), "danger");
	}
};

const live = computed(() => (tokens.data.value ?? []).filter((t) => t.revoked_at === null));

const toggleScope = (scope: TokenScope, on: boolean | "indeterminate") => {
	draft.scopes = on === true ? [...new Set([...draft.scopes, scope])] : draft.scopes.filter((s) => s !== scope);
};
const scopeHelp: Record<TokenScope, string> = {
	read: "Clone and read",
	write: "Push, file and edit",
	admin: "Create and configure",
};

const styles = {
	grid: css({ display: "grid", gap: "5", gridTemplateColumns: { base: "minmax(0, 1fr)", md: "minmax(0, 1fr) 10rem" } }),
	full: css({ gridColumn: "1 / -1" }),
	scopes: css({ display: "flex", gap: { base: "3", sm: "6" }, flexWrap: "wrap" }),
	legend: css({ fontSize: "md", fontWeight: "medium", color: "fg.default", mb: "2" }),
	secret: css({ display: "flex", alignItems: "center", gap: "2", mt: "2", minW: 0 }),
	code: css({
		flex: 1,
		minW: 0,
		fontFamily: "mono",
		fontSize: "sm",
		wordBreak: "break-all",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		px: "2.5",
		py: "1.5",
		borderRadius: "md",
		color: "fg.default",
	}),
	inlineCode: css({ "& code": { fontSize: "xs" } }),
	listHead: css({
		display: "flex",
		alignItems: "center",
		justifyContent: "space-between",
		px: { base: "4", sm: "5" },
		py: "3",
		borderBottomWidth: "1px",
		borderColor: "border.subtle",
		fontSize: "md",
		fontWeight: "semibold",
	}),
	pad: css({ p: { base: "4", sm: "5" } }),
	name: css({ fontWeight: "semibold" }),
};
</script>

<template>
	<SettingsSection
		id="tokens-title"
		title="Access tokens"
		description="For scripts, CI and agents. A token acts for you, with at most your rights."
	>
		<div v-if="created" role="dialog" aria-label="New token" data-token-secret>
			<Alert tone="success" :title="`${created.token.name} was created.`">
				<div :class="styles.secret">
					<code :class="styles.code">{{ created.secret }}</code>
					<CopyButton :text="created.secret" label="Copy the token" />
				</div>
				<p :class="[panel.help]" style="margin-top: 8px">
					Copy it now: this is the only time it is shown, and it cannot be retrieved later. The forge
					keeps only its hash.
				</p>
				<template #actions>
					<Button size="sm" @click="closeSecret">Done</Button>
				</template>
			</Alert>
		</div>

		<form :class="panel.root" @submit.prevent="create">
			<div :class="panel.body">
				<p :class="[panel.text, styles.inlineCode]">
					Send one as <code>Authorization: Bearer …</code>, or use it with <code>tt login --with-token</code>.
				</p>
				<div :class="styles.grid">
					<Field label="Name" :id="`${id}-name`" required v-slot="f">
						<Input v-bind="f" v-model="draft.name" :maxlength="100" placeholder="ci" />
					</Field>
					<Field label="Expires after, in days" :id="`${id}-days`" v-slot="f">
						<input
							:id="f.id"
							v-model.number="draft.days"
							type="number"
							min="1"
							max="365"
							:class="field()"
						/>
					</Field>
					<fieldset :class="styles.full">
						<legend :class="styles.legend">Scopes</legend>
						<div :class="styles.scopes" data-scopes>
							<Checkbox
								v-for="scope in offered"
								:key="scope"
								name="scopes"
								:value="scope"
								:label="scope"
								:description="scopeHelp[scope]"
								:model-value="draft.scopes.includes(scope)"
								@update:model-value="toggleScope(scope, $event)"
							/>
						</div>
						<p v-if="!hasRight('write')" :class="panel.help" style="margin-top: 8px">
							In each repository a token can do at most what you can do there.
						</p>
					</fieldset>
					<div :class="styles.full">
						<Field label="Repositories" :id="`${id}-repos`" optional>
<template #default="f">
							<Input v-bind="f" v-model="draft.repos" mono placeholder="acme/api, acme/*" />
							</template>
<template #help>
								<span :class="styles.inlineCode">Limit it to <code>org/repo</code> or <code>org/*</code>; empty means every repository.</span>
							</template>
						</Field>
					</div>
				</div>
				<ProblemAlert v-if="createError" :error="createError" compact no-retry />
			</div>
			<div :class="panel.footer">
				<p :class="panel.note">The secret is shown once, right after you create it.</p>
				<Button type="submit" variant="solid" size="sm" icon="key" :loading="creating" :disabled="draft.scopes.length === 0">
					{{ creating ? "Creating…" : "Create token" }}
				</Button>
			</div>
		</form>

		<div :class="panel.root">
			<div :class="styles.listHead">
				<span>Your tokens</span>
				<Badge v-if="tokens.data.value" tone="neutral">{{ live.length }}</Badge>
			</div>
			<div v-if="tokens.error.value" :class="styles.pad">
				<ProblemAlert :error="tokens.error.value" compact @retry="tokens.reload()" />
			</div>
			<div v-else-if="!tokens.data.value" :class="styles.pad"><Skeleton :rows="2" /></div>
			<p v-else-if="live.length === 0" :class="panel.empty">No tokens.</p>
			<ul v-else :class="panel.rows" role="list" data-token-list>
				<li v-for="token in live" :key="token.id" :class="panel.row">
					<span :class="panel.tile"><Icon name="key" :size="16" /></span>
					<div :class="panel.main">
						<span :class="panel.primary">
							<span :class="styles.name">{{ token.name }}</span>
							<Badge v-if="token.tool_grant" tone="warning">One tool</Badge>
							<Badge v-for="scope in token.scopes" :key="scope" tone="neutral">{{ scope }}</Badge>
						</span>
						<span :class="panel.meta">
							<span v-if="token.repos">{{ token.repos.join(", ") }}</span>
							<span v-if="token.tool_grant" :title="token.tool_grant.pin">
								{{ token.tool_grant.project || "Repository" }} · {{ token.tool_grant.extension }}/{{ token.tool_grant.tool }}
							</span>
							<span :title="absoluteTime(token.expires_at)">expires {{ relativeTime(token.expires_at) }}</span>
							<span :class="panel.wide">{{ token.last_used_at ? `used ${relativeTime(token.last_used_at)}` : "never used" }}</span>
						</span>
					</div>
					<Button size="sm" variant="danger" @click="revoke(token.id, token.name)">Revoke</Button>
				</li>
			</ul>
		</div>
	</SettingsSection>
</template>
