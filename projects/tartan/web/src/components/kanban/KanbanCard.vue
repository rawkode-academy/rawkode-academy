<script setup lang="ts">
/**
 * A card on a board. It can be dragged to another column, or moved from the keyboard with
 * its column picker; a read-only card does neither.
 */
import { computed } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import type { BoardColumn, Card, PropertyDef } from "../../lib/types.ts";
import PropertyChips from "../issues/PropertyChips.vue";
import Icon from "../ui/Icon.vue";
import Id from "../ui/Id.vue";

const props = defineProps<{
	card: Card;
	columns: BoardColumn[];
	/** The column it is in, or `null` in the unplaced tray. */
	column: string | null;
	defs: PropertyDef[];
	/** Properties the board already shows by position (lanes, groups). */
	exclude: string[];
	showProject: boolean;
	/** Where the card's issue opens, when Issues is installed. */
	issueLink?: { name: string; params: Record<string, string | number> };
	pending: boolean;
	dragging: boolean;
	/** The viewer may not move cards. */
	readonly?: boolean;
}>();
const emit = defineEmits<{
	move: [column: string];
	dragstart: [event: DragEvent];
	dragend: [];
}>();

const targets = computed(() => props.columns.filter((c) => c.value !== props.column));

const styles = {
	card: css({
		position: "relative",
		display: "grid",
		gridTemplateColumns: "minmax(0, 1fr)",
		minW: 0,
		gap: "2",
		p: "3",
		bg: "bg.raised",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		boxShadow: "xs",
		cursor: "grab",
		transitionProperty: "box-shadow, border-color, opacity, transform",
		transitionDuration: "fast",
		transitionTimingFunction: "default",
		_hover: { borderColor: "border.strong", boxShadow: "sm" },
		_focusWithin: { borderColor: "accent.solid" },
		"&:active": { cursor: "grabbing" },
		"&[aria-busy=true]": { borderStyle: "dashed", borderColor: "accent.solid" },
		"&[data-dragging=true]": { opacity: 0.4, transform: "rotate(1deg)" },
	}),
	top: css({ display: "flex", alignItems: "center", gap: "1.5", fontSize: "sm", color: "fg.subtle" }),
	closed: css({ color: "closed", display: "inline-flex", alignItems: "center", gap: "1" }),
	number: css({ fontFamily: "mono" }),
	spacer: css({ flex: 1 }),
	project: css({ fontFamily: "mono", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", minW: 0 }),
	title: css({ fontWeight: "medium", fontSize: "md", color: "fg.default", wordBreak: "break-word" }),
	link: css({
		_hover: { color: "accent.fg", textDecoration: "underline" },
		focusRing: "outside", borderRadius: "sm",
	}),
	grip: css({ color: "fg.subtle" }),
	move: css({
		flexShrink: 0,
		h: "6",
		maxW: "28",
		px: "1.5",
		fontSize: "sm",
		color: "fg.muted",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "sm",
		cursor: "pointer",
		opacity: { base: 1, md: 0 },
		_groupHover: { opacity: 1 },
		_groupFocusWithin: { opacity: 1 },
		focusRing: "outside", _focusVisible: { opacity: 1 },
	}),
};
</script>

<template>
	<article
		:class="['group', styles.card]"
		:data-dragging="props.dragging"
		:draggable="props.readonly ? 'false' : 'true'"
		:aria-label="`#${props.card.number} ${props.card.title}`"
		:aria-busy="props.pending"
		@dragstart="emit('dragstart', $event)"
		@dragend="emit('dragend')"
	>
		<div :class="styles.top">
			<Icon v-if="!props.readonly" name="grip" :size="12" :class="styles.grip" />
			<Id :class="styles.number" :value="`#${props.card.number}`" :copy="false" muted />
			<span v-if="props.card.state === 'closed'" :class="styles.closed"><Icon name="issue-closed" :size="12" /> closed</span>
			<span :class="styles.spacer" />
			<span v-if="props.showProject && props.card.project" :class="styles.project" :title="props.card.project">{{ props.card.project }}</span>
			<select
				v-if="!props.readonly"
				:class="styles.move"
				:aria-label="`Move #${props.card.number} to another column`"
				value=""
				:disabled="props.pending"
				@change="emit('move', ($event.target as HTMLSelectElement).value); ($event.target as HTMLSelectElement).value = ''"
			>
				<option value="" disabled>Move to…</option>
				<option v-for="c in targets" :key="c.value" :value="c.value">{{ c.title }}</option>
			</select>
		</div>
		<div :class="styles.title">
			<RouterLink v-if="props.issueLink" :to="props.issueLink" :class="styles.link" draggable="false">{{ props.card.title }}</RouterLink>
			<span v-else>{{ props.card.title }}</span>
		</div>
		<PropertyChips :defs="props.defs" :values="props.card.properties" :exclude="props.exclude" :limit="4" />
	</article>
</template>
