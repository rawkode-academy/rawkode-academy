<script setup lang="ts">
/**
 * The repository's commands (`command` contributions), in a menu by the repository's name and
 * on Ctrl/Cmd-K: choosing one runs its action with an empty payload and applies the result.
 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useId } from "vue";
import { useRouter } from "vue-router";
import { css } from "styled-system/css";
import { button, kbd } from "styled-system/recipes";
import { client, registry } from "../../lib/client.ts";
import { basePath, commands } from "../../lib/contributions.ts";
import { iconFor } from "../../lib/icons.ts";
import { runAction } from "../../lib/ui-actions.ts";
import Icon from "../ui/Icon.vue";

const props = defineProps<{ org: string; repo: string }>();
const router = useRouter();
const id = useId();

const list = computed(() => commands(registry.get(props.org, props.repo)));
const open = ref(false);
const root = ref<HTMLElement>();
const items = ref<HTMLButtonElement[]>([]);

const show = async () => {
	open.value = true;
	await nextTick();
	items.value[0]?.focus();
};
const close = () => (open.value = false);

const choose = async (command: (typeof list.value)[number]) => {
	close();
	try {
		await runAction(
			(extension, action, body) => client.act(props.org, props.repo, extension, action, body),
			command.extension,
			{ id: command.action },
			{ payload: {} },
			{ router, base: basePath(registry.get(props.org, props.repo), props.org, props.repo, command.extension) },
		);
		void registry.refresh(props.org, props.repo);
	} catch {
		// Shown as a toast.
	}
};

const onMenuKey = (event: KeyboardEvent) => {
	const index = items.value.indexOf(document.activeElement as HTMLButtonElement);
	if (event.key === "Escape") {
		close();
		root.value?.querySelector<HTMLButtonElement>("[aria-haspopup]")?.focus();
	} else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
		event.preventDefault();
		const step = event.key === "ArrowDown" ? 1 : -1;
		items.value[(index + step + items.value.length) % items.value.length]?.focus();
	}
};
const onGlobalKey = (event: KeyboardEvent) => {
	if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k" && list.value.length > 0) {
		event.preventDefault();
		if (open.value) close();
		else void show();
	}
};
const onClick = (event: MouseEvent) => {
	if (open.value && root.value && !root.value.contains(event.target as Node)) close();
};
onMounted(() => {
	document.addEventListener("keydown", onGlobalKey);
	document.addEventListener("click", onClick);
});
onBeforeUnmount(() => {
	document.removeEventListener("keydown", onGlobalKey);
	document.removeEventListener("click", onClick);
});

const styles = {
	root: css({ position: "relative" }),
	menu: css({
		position: "absolute",
		top: "calc(100% + 4px)",
		right: 0,
		zIndex: 30,
		minW: "64",
		p: "1",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		boxShadow: "lg",
		display: "grid",
	}),
	item: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr)",
		alignItems: "center",
		columnGap: "2",
		px: "2.5",
		py: "1.5",
		textAlign: "left",
		borderRadius: "md",
		cursor: "pointer",
		_hover: { bg: "bg.subtle" },
		_focusVisible: { bg: "bg.subtle", outline: "none", boxShadow: "inset 0 0 0 2px token(colors.focus)" },
	}),
	icon: css({ color: "fg.subtle", gridRow: "span 2" }),
	title: css({ fontSize: "md", fontWeight: "medium" }),
	from: css({ fontSize: "xs", color: "fg.subtle" }),
	label: css({ display: { base: "none", md: "inline" } }),
	hint: css({ display: { base: "none", md: "inline-flex" }, gap: "0.5" }),
};
</script>

<template>
	<div v-if="list.length > 0" ref="root" :class="styles.root">
		<button
			type="button"
			:class="button({ size: 'sm', variant: 'ghost' })"
			aria-haspopup="menu"
			aria-label="Commands"
			:aria-expanded="open"
			:aria-controls="id"
			@click.stop="open ? close() : show()"
		>
			<Icon name="terminal" :size="14" /> <span :class="styles.label">Commands</span>
			<span :class="styles.hint" aria-hidden="true"><kbd :class="kbd()">Ctrl</kbd><kbd :class="kbd()">K</kbd></span>
		</button>
		<div v-if="open" :id="id" :class="styles.menu" role="menu" aria-label="Commands" @keydown="onMenuKey">
			<button
				v-for="command in list"
				:key="`${command.extension}/${command.id}`"
				ref="items"
				type="button"
				role="menuitem"
				:class="styles.item"
				@click="choose(command)"
			>
				<Icon :name="iconFor(command.icon)" :size="15" :class="styles.icon" />
				<span :class="styles.title">{{ command.title }}</span>
				<span :class="styles.from">{{ command.extensionName }}</span>
			</button>
		</div>
	</div>
</template>
