<script setup lang="ts">
/**
 * A card of a `board` node. It can be dragged to another column, or moved from the keyboard
 * with its column picker; a read-only card does neither. Its title links where the card's
 * `href` says; its badges show their tone, or a label hue from their text when they have none.
 */
import { computed } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { chip } from "styled-system/recipes";
import { hueOf } from "../../lib/hue.ts";
import { type BoardCard, type BoardColumn, isTone } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import { toneBadge, UiCell } from "../ext/nodes.ts";
import Icon from "../ui/Icon.vue";

const props = defineProps<{
	card: BoardCard;
	columns: BoardColumn[];
	/** The column it is in. */
	column: string;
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

const context = useUiContext();
const targets = computed(() => props.columns.filter((c) => c.id !== props.column));
const link = computed(() => (props.card.href ? context.link(props.card.href) : null));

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
	top: css({ display: "flex", alignItems: "flex-start", gap: "1.5", minW: 0 }),
	chips: css({ display: "flex", flexWrap: "wrap", gap: "1" }),
	fields: css({ display: "flex", flexWrap: "wrap", gap: "2", fontSize: "sm", color: "fg.muted" }),
	title: css({ flex: 1, minW: 0, fontWeight: "medium", fontSize: "md", color: "fg.default", wordBreak: "break-word" }),
	link: css({
		_hover: { color: "accent.fg", textDecoration: "underline" },
		focusRing: "outside", borderRadius: "sm",
	}),
	grip: css({ color: "fg.subtle", mt: "1", flexShrink: 0 }),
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
		:aria-label="props.card.title"
		:aria-busy="props.pending"
		@dragstart="emit('dragstart', $event)"
		@dragend="emit('dragend')"
	>
		<div :class="styles.top">
			<Icon v-if="!props.readonly" name="grip" :size="12" :class="styles.grip" />
			<div :class="styles.title">
				<RouterLink v-if="link && 'to' in link" :to="link.to" :class="styles.link" draggable="false">{{ props.card.title }}</RouterLink>
				<a v-else-if="link" :href="link.href" :class="styles.link" target="_blank" rel="noopener noreferrer">{{ props.card.title }}</a>
				<span v-else>{{ props.card.title }}</span>
			</div>
			<select
				v-if="!props.readonly"
				:class="styles.move"
				:aria-label="`Move ${props.card.title} to another column`"
				value=""
				:disabled="props.pending"
				@change="emit('move', ($event.target as HTMLSelectElement).value); ($event.target as HTMLSelectElement).value = ''"
			>
				<option value="" disabled>Move to…</option>
				<option v-for="c in targets" :key="c.id" :value="c.id">{{ c.title }}</option>
			</select>
		</div>
		<div v-if="props.card.badges?.length" :class="styles.chips">
			<span
				v-for="(b, index) in props.card.badges"
				:key="index"
				:class="isTone(b.tone) ? toneBadge(b.tone) : chip({ hue: hueOf(b.text) })"
			>{{ b.text }}</span>
		</div>
		<div v-if="props.card.fields?.length" :class="styles.fields">
			<UiCell v-for="(field, index) in props.card.fields" :key="index" :cell="field" />
		</div>
	</article>
</template>
