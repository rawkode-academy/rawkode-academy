<script setup lang="ts">
/**
 * The repository's push mirrors, from its `tartan.cue`: where each goes, how its last push went,
 * and the deploy key the forge made for it, which an admin of the mirror adds there with write
 * access. Hidden when the repository has none.
 */
import { css } from "styled-system/css";
import { Badge } from "./ds/index.ts";
import type { Tone } from "./ds/types.ts";
import CopyButton from "./ui/CopyButton.vue";
import { client } from "../lib/client.ts";
import { useResource } from "../lib/resource.ts";
import type { MirrorStatus } from "../lib/types.ts";

const props = defineProps<{ org: string; repo: string }>();

const mirrors = useResource(
	(signal) => client.mirrors(props.org, props.repo, signal),
	[() => props.org, () => props.repo],
);

const tones: Record<MirrorStatus["state"], Tone> = {
	pending: "neutral",
	synced: "success",
	diverged: "warning",
	failed: "danger",
	unconfigured: "danger",
};

const styles = {
	section: css({ display: "grid", gap: "3" }),
	title: css({ fontSize: "md", fontWeight: "semibold", color: "fg.default" }),
	mirror: css({ display: "grid", gap: "1.5", "& + &": { pt: "3", borderTopWidth: "1px", borderColor: "border.subtle" } }),
	head: css({ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "2" }),
	name: css({ fontWeight: "medium" }),
	url: css({ fontFamily: "mono", fontSize: "xs", color: "fg.muted", overflowWrap: "anywhere" }),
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
		"& code": { fontFamily: "mono", fontSize: "xs", minW: 0, flex: "1", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" },
	}),
	note: css({ fontSize: "sm", color: "fg.muted", textWrap: "pretty", overflowWrap: "anywhere" }),
};
</script>

<template>
	<section v-if="mirrors.data.value?.length" :class="styles.section" aria-labelledby="mirrors-title">
		<h2 id="mirrors-title" :class="styles.title">Mirrors</h2>
		<div v-for="mirror in mirrors.data.value" :key="mirror.name" :class="styles.mirror">
			<div :class="styles.head">
				<span :class="styles.name">{{ mirror.name }}</span>
				<Badge :tone="tones[mirror.state]" dot>{{ mirror.state }}</Badge>
			</div>
			<span :class="styles.url">{{ mirror.url }}</span>
			<div :class="styles.key">
				<code :title="mirror.public_key">{{ mirror.public_key }}</code>
				<CopyButton :text="mirror.public_key" :label="`Copy the deploy key of ${mirror.name}`" icon-only size="xs" />
			</div>
			<p :class="styles.note">Add this key to the mirror as a deploy key with write access.</p>
			<p v-if="mirror.detail" :class="styles.note">{{ mirror.detail }}</p>
			<p v-for="refused in mirror.rejected ?? []" :key="refused.ref" :class="styles.note">
				{{ refused.ref }}: {{ refused.reason }}
			</p>
		</div>
	</section>
</template>
