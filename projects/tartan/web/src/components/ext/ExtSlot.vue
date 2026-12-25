<script setup lang="ts">
/**
 * Every contribution to one slot (`entity.panel:issue`, `repo.overview.widget`, …), in
 * installation order, each in a card headed by its title (or its extension's name). Shows
 * nothing when nothing is contributed.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import { registry } from "../../lib/client.ts";
import { inSlot, type ViewContext } from "../../lib/contributions.ts";
import { iconFor } from "../../lib/icons.ts";
import { Icon } from "../ds/index.ts";
import ExtView from "./ExtView.vue";

const props = defineProps<{ org: string; repo: string; slot: string; view?: ViewContext }>();

const entries = computed(() => inSlot(registry.get(props.org, props.repo), props.slot));

const cardStyles = card();
const styles = {
	list: css({ display: "grid", gap: "4", _empty: { display: "none" } }),
	title: css({ display: "flex", alignItems: "center", gap: "2" }),
	icon: css({ color: "fg.subtle" }),
	from: css({ fontSize: "sm", color: "fg.subtle", fontWeight: "normal" }),
	// A panel is a small place: its document's headings step down.
	body: css({ p: "4 !important", "& h2": { fontSize: "lg !important" }, "& h3": { fontSize: "md !important" } }),
};
</script>

<template>
	<div :class="styles.list" :data-slot="props.slot">
		<section
			v-for="entry in entries"
			:key="`${entry.extension}/${entry.id}`"
			:class="cardStyles.root"
			:aria-label="entry.title ?? entry.extensionName"
		>
			<div :class="cardStyles.header">
				<h3 :class="[cardStyles.title, styles.title]">
					<Icon :name="iconFor(entry.icon)" :size="15" :class="styles.icon" />
					{{ entry.title ?? entry.extensionName }}
				</h3>
				<span v-if="entry.title" :class="styles.from">{{ entry.extensionName }}</span>
			</div>
			<div :class="[cardStyles.body, styles.body]">
				<ExtView :org="props.org" :repo="props.repo" :contribution="entry" :view="props.view" />
			</div>
		</section>
	</div>
</template>
