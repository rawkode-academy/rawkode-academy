<script setup lang="ts">
/**
 * A card of a `board` node. It can be dragged to another column, or moved from the keyboard
 * with its column picker; a read-only card does neither. Its reference (`#12`) and badges head
 * it; its title links where the card's `href` says, or to the page showing its `entity`; its
 * properties show as chips typed and coloured by the board's definitions; its badges show their
 * tone, or a label hue from their text when they have none.
 */
import { computed } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { hueOf } from "../../lib/hue.ts";
import { iconFor } from "../../lib/icons.ts";
import { type BoardCard, type BoardColumn, isTone } from "../../lib/tartan-ui.ts";
import type { PropertyDef } from "../../lib/types.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import { toneBadge, toneText, UiCell } from "../ext/nodes.ts";
import PersonAvatar from "../ext/PersonAvatar.vue";
import PropertyChips from "../ext/PropertyChips.vue";
import { propertyTitle } from "../../lib/properties.ts";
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
	/** The board's property definitions, for the card's chips. */
	defs?: PropertyDef[];
	chipLimit?: number;
	/** Properties the board already shows (its columns'), left off the card. */
	exclude?: string[];
}>();
const emit = defineEmits<{
	move: [column: string];
	dragstart: [event: DragEvent];
	dragend: [];
}>();

const context = useUiContext();
const targets = computed(() => props.columns.filter((c) => c.id !== props.column));
const link = computed(() => {
	if (props.card.href) return context.link(props.card.href);
	const entity = props.card.entity;
	const to = entity ? context.entityLink(entity.kind, entity.id) : null;
	return to ? { to } : null;
});
const label = computed(() => (props.card.ref ? `${props.card.ref} ${props.card.title}` : props.card.title));
/** Badges with an icon read as a state beside the reference; the rest as chips below. */
const stateBadges = computed(() => props.card.badges?.filter((b) => b.icon) ?? []);
const chipBadges = computed(() => props.card.badges?.filter((b) => !b.icon) ?? []);
const hasHead = computed(() => !!props.card.ref || stateBadges.value.length > 0);

/** People among the card's properties (an assignee): an avatar at its foot. */
const people = computed(() =>
	(props.defs ?? [])
		.filter((d) => d.kind === "person" && !props.exclude?.includes(d.name))
		.map((d) => ({ name: d.name, title: propertyTitle(d), id: props.card.properties?.[d.name] }))
		.filter((p): p is { name: string; title: string; id: string } => typeof p.id === "string" && p.id !== ""),
);
const hasChips = computed(() => !!props.card.properties && !!props.defs?.length);
const hasFoot = computed(() => chipBadges.value.length > 0 || hasChips.value || people.value.length > 0 || !!props.card.fields?.length);

const styles = {
	card: css({
		position: "relative",
		display: "grid",
		gridTemplateColumns: "minmax(0, 1fr)",
		minW: 0,
		gap: "2",
		px: "3.5",
		py: "3",
		bg: "bg.raised",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "sm",
		cursor: "grab",
		transitionProperty: "box-shadow, border-color, opacity, transform",
		transitionDuration: "fast",
		transitionTimingFunction: "default",
		_hover: { borderColor: "border.strong", boxShadow: "md", transform: "translateY(-1px)" },
		_focusWithin: { borderColor: "accent.solid" },
		"&:active": { cursor: "grabbing" },
		"&[aria-busy=true]": { borderStyle: "dashed", borderColor: "accent.solid" },
		"&[data-dragging=true]": { opacity: 0.4, transform: "rotate(1deg)" },
		"&[draggable=false]": { cursor: "default" },
	}),
	top: css({ display: "flex", alignItems: "center", gap: "1.5", minW: 0, minH: "5" }),
	ref: css({ fontSize: "sm", color: "fg.subtle", fontVariantNumeric: "tabular-nums", flexShrink: 0 }),
	state: css({ display: "inline-flex", alignItems: "center", gap: "1", fontSize: "sm" }),
	spacer: css({ flex: 1 }),
	foot: css({ display: "flex", alignItems: "center", gap: "2", minW: 0 }),
	footChips: css({ display: "flex", flexWrap: "wrap", gap: "1.5", flex: 1, minW: 0 }),
	people: css({ display: "inline-flex", alignItems: "center", flexShrink: 0, ml: "auto", "& > * + *": { ml: "-1.5" } }),
	badge: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		h: "6",
		px: "2",
		borderRadius: "full",
		borderWidth: "1px",
		borderColor: "border.default",
		bg: "bg.raised",
		color: "fg.default",
		fontSize: "sm",
		fontWeight: "medium",
		whiteSpace: "nowrap",
	}),
	dot: css({ w: "2", h: "2", flexShrink: 0, borderRadius: "full", bg: "var(--hue)" }),
	fields: css({ display: "flex", flexWrap: "wrap", gap: "2", fontSize: "sm", color: "fg.muted" }),
	title: css({ flex: 1, minW: 0, fontWeight: "medium", fontSize: "md", lineHeight: "snug", color: "fg.default", wordBreak: "break-word", textWrap: "pretty" }),
	link: css({
		_hover: { color: "accent.fg" },
		focusRing: "outside",
		borderRadius: "sm",
	}),
	grip: css({ color: "fg.subtle", flexShrink: 0, opacity: 0, transition: "opacity 120ms", _groupHover: { opacity: 1 } }),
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
		borderRadius: "md",
		cursor: "pointer",
		opacity: { base: 1, md: 0 },
		_groupHover: { opacity: 1 },
		_groupFocusWithin: { opacity: 1 },
		focusRing: "outside",
		_focusVisible: { opacity: 1 },
	}),
};
</script>

<template>
	<article
		:class="['group', styles.card]"
		:data-dragging="props.dragging"
		:draggable="props.readonly ? 'false' : 'true'"
		:aria-label="label"
		:aria-busy="props.pending"
		data-board-card
		@dragstart="emit('dragstart', $event)"
		@dragend="emit('dragend')"
	>
		<div v-if="hasHead || !props.readonly" :class="styles.top">
			<span v-if="props.card.ref" :class="styles.ref">{{ props.card.ref }}</span>
			<span
				v-for="(b, index) in stateBadges"
				:key="index"
				:class="[styles.state, isTone(b.tone) ? toneText[b.tone] : undefined]"
			><Icon :name="iconFor(b.icon)" :size="12" /> {{ b.text }}</span>
			<span :class="styles.spacer" />
			<Icon v-if="!props.readonly" name="grip" :size="12" :class="styles.grip" />
			<select
				v-if="!props.readonly"
				:class="styles.move"
				:aria-label="`Move ${label} to another column`"
				value=""
				:disabled="props.pending"
				@change="emit('move', ($event.target as HTMLSelectElement).value); ($event.target as HTMLSelectElement).value = ''"
			>
				<option value="" disabled>Move to…</option>
				<option v-for="c in targets" :key="c.id" :value="c.id">{{ c.title }}</option>
			</select>
		</div>
		<div :class="styles.title">
			<RouterLink v-if="link && 'to' in link" :to="link.to" :class="styles.link" draggable="false">{{ props.card.title }}</RouterLink>
			<a v-else-if="link" :href="link.href" :class="styles.link" target="_blank" rel="noopener noreferrer">{{ props.card.title }}</a>
			<span v-else>{{ props.card.title }}</span>
		</div>
		<div v-if="hasFoot" :class="styles.foot">
			<div :class="styles.footChips">
				<template v-for="(b, index) in chipBadges" :key="index">
					<span v-if="isTone(b.tone)" :class="toneBadge(b.tone)">{{ b.text }}</span>
					<span v-else :class="styles.badge" :style="{ '--hue': `var(--colors-label-${hueOf(b.text)}-solid)` }">
						<span :class="styles.dot" aria-hidden="true" />{{ b.text }}
					</span>
				</template>
				<PropertyChips
					v-if="hasChips"
					:defs="props.defs!"
					:values="props.card.properties!"
					:exclude="props.exclude"
					:limit="props.chipLimit ?? 4"
					avatars
				/>
				<div v-if="props.card.fields?.length" :class="styles.fields">
					<UiCell v-for="(field, index) in props.card.fields" :key="index" :cell="field" />
				</div>
			</div>
			<span v-if="people.length" :class="styles.people">
				<PersonAvatar v-for="p in people" :key="p.name" :id="p.id" :role="p.title" size="sm" />
			</span>
		</div>
	</article>
</template>
