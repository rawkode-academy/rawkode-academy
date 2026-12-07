<script setup lang="ts">
/**
 * The branch or tag a page shows, and a menu to switch: branches and tags filtered as you type,
 * one page each from the forge.
 */
import { computed, ref, useId, watch } from "vue";
import { css } from "styled-system/css";
import { client } from "../../lib/client.ts";
import { shortSha, type RefHead } from "../../lib/code.ts";
import { button, menu } from "styled-system/recipes";
import { Input, Popover } from "../ds/index.ts";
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

const findId = useId();
const menuStyles = menu();
const styles = {
	trigger: css({ maxW: "64", fontFamily: "mono", fontSize: "sm", fontWeight: "medium", "& svg": { color: "fg.subtle", flexShrink: 0 } }),
	label: css({ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	search: css({ p: "2", borderBottomWidth: "1px", borderColor: "border.subtle" }),
	list: css({ maxH: "80", overflowY: "auto", p: "1" }),
	item: css({ w: "full", textAlign: "left", fontFamily: "mono", fontSize: "sm", _hover: { bg: "bg.hover" }, _focusVisible: { bg: "bg.hover" } }),
	itemIcon: css({ color: "fg.subtle", flexShrink: 0 }),
	itemName: css({ flex: 1, minW: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	check: css({ color: "accent.fg", flexShrink: 0 }),
	current: css({ fontWeight: "semibold" }),
	none: css({ px: "2", py: "1.5", color: "fg.subtle", fontSize: "sm" }),
	hidden: css({ srOnly: true }),
};
</script>

<template>
	<Popover v-model:open="open" flush width="18rem" label="Switch branch or tag">
		<template #trigger>
			<button type="button" :class="[button({ variant: 'outline', size: 'sm' }), styles.trigger]" :title="props.current">
				<Icon :name="props.kind === 'commit' ? 'change' : 'branch'" :size="14" />
				<span :class="styles.label">{{ label }}</span>
				<Icon name="chevron-down" :size="12" />
			</button>
		</template>
		<div>
			<div :class="styles.search">
				<label :for="findId" :class="styles.hidden">Find a branch or tag</label>
				<Input :id="findId" v-model="query" size="sm" icon="search" placeholder="Find a branch or tag" autofocus />
			</div>
			<p v-if="failed" :class="styles.none">Could not list branches and tags.</p>
			<div v-else :class="styles.list">
				<div :class="menuStyles.label">Branches</div>
				<button
					v-for="b in branches"
					:key="`b:${b.name}`"
					type="button"
					:class="[menuStyles.item, styles.item, b.name === props.current && styles.current]"
					:aria-current="b.name === props.current"
					@click="choose(b.name)"
				>
					<Icon name="branch" :size="13" :class="styles.itemIcon" />
					<span :class="styles.itemName">{{ b.name }}</span>
					<Icon v-if="b.name === props.current" name="check" :size="14" :class="styles.check" />
				</button>
				<p v-if="branches.length === 0" :class="styles.none">No branches match.</p>
				<div :class="menuStyles.label">Tags</div>
				<button
					v-for="t in tags"
					:key="`t:${t.name}`"
					type="button"
					:class="[menuStyles.item, styles.item, t.name === props.current && styles.current]"
					:aria-current="t.name === props.current"
					@click="choose(t.name)"
				>
					<Icon name="tag" :size="13" :class="styles.itemIcon" />
					<span :class="styles.itemName">{{ t.name }}</span>
					<Icon v-if="t.name === props.current" name="check" :size="14" :class="styles.check" />
				</button>
				<p v-if="tags.length === 0" :class="styles.none">No tags match.</p>
			</div>
		</div>
	</Popover>
</template>
