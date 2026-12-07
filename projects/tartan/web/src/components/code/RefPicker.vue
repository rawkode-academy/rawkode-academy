<script setup lang="ts">
/**
 * The branch or tag a page shows, and a menu to switch: branches and tags filtered as you type,
 * one page each from the forge.
 */
import { computed, ref, watch } from "vue";
import { css } from "styled-system/css";
import { client } from "../../lib/client.ts";
import { shortSha, type RefHead } from "../../lib/code.ts";
import Icon from "../ui/Icon.vue";

const props = defineProps<{ org: string; repo: string; current: string; kind?: string }>();
const emit = defineEmits<{ select: [string] }>();

const open = ref(false);
const query = ref("");
const branches = ref<RefHead[]>([]);
const tags = ref<RefHead[]>([]);
const failed = ref(false);
let controller: AbortController | undefined;

const load = async () => {
	controller?.abort();
	const current = new AbortController();
	controller = current;
	try {
		const q = query.value.trim();
		const [b, t] = await Promise.all([
			client.code.listRefs(props.org, props.repo, "branches", { q, n: 50 }, current.signal),
			client.code.listRefs(props.org, props.repo, "tags", { q, n: 50 }, current.signal),
		]);
		branches.value = b.refs;
		tags.value = t.refs;
		failed.value = false;
	} catch (error) {
		if (error instanceof DOMException && error.name === "AbortError") return;
		failed.value = true;
	}
};

let timer: ReturnType<typeof setTimeout> | undefined;
watch(query, () => {
	clearTimeout(timer);
	timer = setTimeout(() => void load(), 150);
});
watch(open, (value) => {
	if (value) void load();
});

const label = computed(() => (props.kind === "commit" ? shortSha(props.current) : props.current));
const choose = (name: string) => {
	open.value = false;
	emit("select", name);
};

const styles = {
	root: css({ position: "relative" }),
	trigger: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		h: "8",
		px: "2.5",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		bg: "bg.surface",
		fontFamily: "mono",
		fontSize: "sm",
		maxW: "64",
		_hover: { bg: "bg.subtle" },
	}),
	label: css({ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	menu: css({
		position: "absolute",
		zIndex: 20,
		top: "calc(100% + 4px)",
		left: 0,
		w: "72",
		maxH: "96",
		overflowY: "auto",
		bg: "bg.raised",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		boxShadow: "lg",
		p: "1.5",
	}),
	input: css({
		w: "full",
		h: "8",
		px: "2",
		mb: "1",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		bg: "bg.surface",
		fontSize: "sm",
	}),
	group: css({ px: "2", pt: "2", pb: "1", fontSize: "xs", fontWeight: "semibold", color: "fg.subtle", textTransform: "uppercase", letterSpacing: "0.04em" }),
	item: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		w: "full",
		textAlign: "left",
		px: "2",
		py: "1.5",
		borderRadius: "md",
		fontFamily: "mono",
		fontSize: "sm",
		_hover: { bg: "bg.subtle" },
		"&[aria-current=true]": { color: "accent.fg", fontWeight: "semibold" },
	}),
	none: css({ px: "2", py: "2", color: "fg.muted", fontSize: "sm" }),
};
</script>

<template>
	<div :class="styles.root" @keydown.esc="open = false">
		<button type="button" :class="styles.trigger" :aria-expanded="open" aria-haspopup="listbox" @click="open = !open">
			<Icon name="branch" :size="14" />
			<span :class="styles.label">{{ label }}</span>
			<Icon name="chevron-down" :size="12" />
		</button>
		<div v-if="open" :class="styles.menu" role="dialog" aria-label="Switch branch or tag">
			<input v-model="query" :class="styles.input" placeholder="Find a branch or tag" aria-label="Find a branch or tag" autofocus />
			<p v-if="failed" :class="styles.none">Could not list branches and tags.</p>
			<template v-else>
				<div :class="styles.group">Branches</div>
				<button
					v-for="b in branches"
					:key="`b:${b.name}`"
					type="button"
					:class="styles.item"
					:aria-current="b.name === props.current"
					@click="choose(b.name)"
				>
					{{ b.name }}
				</button>
				<p v-if="branches.length === 0" :class="styles.none">No branches match.</p>
				<div :class="styles.group">Tags</div>
				<button
					v-for="t in tags"
					:key="`t:${t.name}`"
					type="button"
					:class="styles.item"
					:aria-current="t.name === props.current"
					@click="choose(t.name)"
				>
					{{ t.name }}
				</button>
				<p v-if="tags.length === 0" :class="styles.none">No tags match.</p>
			</template>
		</div>
	</div>
</template>
