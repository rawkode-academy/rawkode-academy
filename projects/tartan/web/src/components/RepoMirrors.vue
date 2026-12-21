<script setup lang="ts">
/**
 * The repository's push mirrors, from its `tartan.cue`: where each goes, how its last push went,
 * and the deploy key the forge made for it (or a control to provision one before the first push),
 * which an admin of the mirror adds there with write access.
 */
import { reactive, watch } from "vue";
import { css } from "styled-system/css";
import { Badge, Button } from "./ds/index.ts";
import type { Tone } from "./ds/types.ts";
import { panel } from "./settings/panel.ts";
import CopyButton from "./ui/CopyButton.vue";
import ProblemAlert from "./ui/ProblemAlert.vue";
import Skeleton from "./ui/Skeleton.vue";
import { client } from "../lib/client.ts";
import { useResource } from "../lib/resource.ts";
import { absoluteTime, relativeTime } from "../lib/time.ts";
import type { MirrorStatus } from "../lib/types.ts";

const props = defineProps<{ org: string; repo: string }>();

const mirrors = useResource(
	(signal) => client.mirrors(props.org, props.repo, signal),
	[() => props.org, () => props.repo],
);

const provisioning = reactive<Record<string, boolean>>({});
const provisionErrors = reactive<Record<string, unknown>>({});

watch([() => props.org, () => props.repo], () => {
	for (const key of Object.keys(provisioning)) delete provisioning[key];
	for (const key of Object.keys(provisionErrors)) delete provisionErrors[key];
});

const generateKey = async (name: string): Promise<void> => {
	if (provisioning[name]) return;
	provisioning[name] = true;
	delete provisionErrors[name];
	try {
		const updated = await client.provisionMirrorKey(props.org, props.repo, name);
		const current = mirrors.data.value;
		if (current) {
			mirrors.set(current.map((item) => (item.name === name ? updated : item)));
		} else {
			await mirrors.reload({ quiet: true });
		}
	} catch (cause) {
		provisionErrors[name] = cause;
	} finally {
		provisioning[name] = false;
	}
};

const tones: Record<MirrorStatus["state"], Tone> = {
	pending: "neutral",
	synced: "success",
	diverged: "warning",
	blocked: "danger",
	failed: "danger",
	unconfigured: "danger",
};

const styles = {
	head: css({ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "2" }),
	name: css({ fontWeight: "semibold", color: "fg.default" }),
	url: css({ fontFamily: "mono", fontSize: "xs", color: "fg.muted", overflowWrap: "anywhere" }),
	field: css({ display: "grid", gap: "1.5" }),
	label: css({ fontSize: "sm", fontWeight: "medium", color: "fg.default" }),
	key: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		px: "2",
		py: "1.5",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.subtle",
		borderRadius: "md",
		"& code": { fontFamily: "mono", fontSize: "xs", minW: 0, flex: "1", overflowWrap: "anywhere" },
	}),
	provisionRow: css({
		display: "flex",
		flexWrap: "wrap",
		alignItems: "center",
		gap: "2",
	}),
	times: css({ display: "flex", flexWrap: "wrap", gap: "3", fontSize: "xs", color: "fg.muted" }),
	refused: css({ display: "grid", gap: "1", fontSize: "sm", color: "fg.muted", "& code": { fontSize: "xs" } }),
	remote: css({
		fontFamily: "mono",
		fontSize: "xs",
		color: "fg.muted",
		bg: "bg.subtle",
		borderRadius: "md",
		px: "2",
		py: "1.5",
		whiteSpace: "pre-wrap",
		overflowWrap: "anywhere",
		maxH: "48",
		overflowY: "auto",
	}),
	note: css({ fontSize: "sm", color: "fg.muted", textWrap: "pretty", overflowWrap: "anywhere", "& code": { fontSize: "xs" } }),
};
</script>

<template>
	<ProblemAlert v-if="mirrors.error.value" :error="mirrors.error.value" compact @retry="mirrors.reload()" />
	<Skeleton v-else-if="!mirrors.data.value" :rows="2" />
	<div v-else-if="mirrors.data.value.length === 0" :class="panel.root">
		<div :class="panel.body">
			<p :class="styles.note">
				This repository isn’t mirrored. Add one under <code>mirrors</code> in its <code>tartan.cue</code>, and its deploy key
				shows here.
			</p>
		</div>
	</div>
	<div v-for="mirror in mirrors.data.value" v-else :key="mirror.name" :class="panel.root" data-testid="mirror">
		<div :class="panel.body">
			<div :class="styles.head">
				<span :class="styles.name">{{ mirror.name }}</span>
				<Badge :tone="tones[mirror.state]" dot>{{ mirror.state }}</Badge>
			</div>
			<span :class="styles.url">{{ mirror.url }}</span>
			<div :class="styles.times" data-testid="mirror-times">
				<span v-if="mirror.at_ms" :title="absoluteTime(mirror.at_ms)">Last attempt {{ relativeTime(mirror.at_ms) }}</span>
				<span v-if="mirror.synced_ms" :title="absoluteTime(mirror.synced_ms)">Last synced {{ relativeTime(mirror.synced_ms) }}</span>
				<span v-else-if="mirror.at_ms">Not synced since Tartan started</span>
			</div>
			<div :class="styles.field">
				<span :class="styles.label">Deploy key</span>
				<template v-if="mirror.public_key.trim().length > 0">
					<div :class="styles.key">
						<code>{{ mirror.public_key }}</code>
						<CopyButton :text="mirror.public_key" :label="`Copy the deploy key of ${mirror.name}`" icon-only size="xs" />
					</div>
					<p :class="styles.note">Add this key to the mirror as a deploy key with write access.</p>
				</template>
				<template v-else>
					<div :class="styles.provisionRow">
						<Button
							size="sm"
							variant="solid"
							:loading="Boolean(provisioning[mirror.name])"
							data-testid="generate-deploy-key"
							@click="generateKey(mirror.name)"
						>
							Generate deploy key
						</Button>
					</div>
					<p :class="styles.note">
						No deploy key has been generated yet. Generate one now so you can add it to the mirror before the first push.
					</p>
					<ProblemAlert
						v-if="provisionErrors[mirror.name]"
						:error="provisionErrors[mirror.name]"
						compact
						@retry="generateKey(mirror.name)"
					/>
				</template>
			</div>
			<p v-if="mirror.detail" :class="styles.note">{{ mirror.detail }}</p>
			<ul v-if="mirror.rejected?.length" :class="styles.refused" data-testid="mirror-rejected">
				<li v-for="refused in mirror.rejected" :key="refused.ref">
					<code>{{ refused.ref }}</code>: {{ refused.reason }}
					<span :title="absoluteTime(refused.at_ms)">({{ relativeTime(refused.at_ms) }})</span>
				</li>
			</ul>
			<pre v-if="mirror.remote?.length" :class="styles.remote" data-testid="mirror-remote">{{ mirror.remote.join("\n") }}</pre>
		</div>
	</div>
</template>
