import { enableAutoUnmount, mount } from "@vue/test-utils";
import { afterEach, describe, expect, it } from "vitest";
import { defineComponent, h, nextTick, ref } from "vue";
import {
	Avatar, Button, type Check, type Column, CommentBox, DataTable, DiffLines, type DiffLine, Field, FileList, hueOf, InlineEdit, Input, Item, LandPanel, matches, Page, PlaceBar, RepoIcon, StatusMark, TaskList,
} from "@tartan/design-system";
import { cloth, weightOf } from "../src/lib/weave.ts";

enableAutoUnmount(afterEach);

describe("Button", () => {
	it("is a button, or a link when it goes somewhere", () => {
		expect(mount(Button).element.tagName).toBe("BUTTON");
		const link = mount(Button, { props: { href: "/a" } });
		expect(link.element.tagName).toBe("A");
		expect(link.attributes("href")).toBe("/a");
	});
	it("uses the app's router when there is one, and a plain link when there isn't", () => {
		expect(mount(Button, { props: { to: "/a" } }).attributes("href")).toBe("/a");
		const RouterLink = defineComponent({ props: ["to"], setup: (props, { slots }) => () => h("a", { "data-router": props.to }, slots.default?.()) });
		expect(mount(Button, { props: { to: "/a" }, global: { components: { RouterLink } } }).attributes("data-router")).toBe("/a");
	});
	it("refuses presses while loading, and as a disabled link", async () => {
		let pressed = 0;
		const press = () => void pressed++;
		await mount(Button, { props: { loading: true }, attrs: { onClick: press } }).trigger("click");
		await mount(Button, { props: { href: "#a", disabled: true }, attrs: { onClick: press } }).trigger("click");
		expect(pressed).toBe(0);
		await mount(Button, { attrs: { onClick: press } }).trigger("click");
		expect(pressed).toBe(1);
	});
});

describe("Field", () => {
	it("labels its control, and describes it by the error once there is one", async () => {
		const error = ref<string | null>(null);
		const Host = defineComponent(() => () => h(Field, { label: "Title", help: "Short and specific", error: error.value }, { default: (f: object) => h(Input, f) }));
		const wrapper = mount(Host);
		const input = wrapper.get("input");
		const described = () => wrapper.get(`[id="${input.attributes("aria-describedby")}"]`).text();
		expect(wrapper.get("label").attributes("for")).toBe(input.attributes("id"));
		expect(described()).toBe("Short and specific");
		error.value = "A title is required";
		await nextTick();
		expect(input.attributes("aria-invalid")).toBe("true");
		expect(described()).toBe("A title is required");
		expect(wrapper.get("[role=alert]").text()).toBe("A title is required");
	});
});

describe("InlineEdit", () => {
	it("keeps the new text on Enter and the old on Escape", async () => {
		const wrapper = mount(InlineEdit, { props: { modelValue: "Old", label: "Title", "onUpdate:modelValue": (v: string) => wrapper.setProps({ modelValue: v }) } });
		const edit = async (text: string, key: string) => {
			await wrapper.get("[role=button]").trigger("click");
			await wrapper.get("input").setValue(text);
			await wrapper.get("input").trigger("keydown", { key });
		};
		await edit("New", "Enter");
		expect(wrapper.get("[role=button]").text()).toBe("New");
		await edit("Dropped", "Escape");
		expect(wrapper.get("[role=button]").text()).toBe("New");
		expect(wrapper.emitted("commit")).toEqual([["New"]]);
	});
	it("won't empty something required", async () => {
		const wrapper = mount(InlineEdit, { props: { modelValue: "Keep", label: "Title", required: true } });
		await wrapper.get("[role=button]").trigger("click");
		await wrapper.get("input").setValue("  ");
		await wrapper.get("input").trigger("keydown", { key: "Enter" });
		expect(wrapper.emitted("commit")).toBeUndefined();
		expect(wrapper.emitted("cancel")).toHaveLength(1);
	});
});

describe("people and repositories", () => {
	it("shows initials without a picture, and the same hue for the same name", () => {
		expect(mount(Avatar, { props: { name: "Ada Lovelace" } }).text()).toBe("AL");
		expect(mount(Avatar, { props: { name: "@rawkode" } }).text()).toBe("R");
		expect(hueOf("rawkode")).toBe(hueOf("rawkode"));
	});
	it("falls back to a letter when an icon won't load", async () => {
		const wrapper = mount(RepoIcon, { props: { name: "cuenv", src: "/gone.svg" } });
		await wrapper.get("img").trigger("error");
		expect(wrapper.text()).toBe("C");
	});
});

describe("StatusMark", () => {
	it("draws every state differently, so none is told by colour alone", () => {
		const all = ["open", "draft", "waiting", "running", "passed", "failed", "landed", "closed", "issue", "todo"] as const;
		const shapes = all.map((status) => mount(StatusMark, { props: { status } }).element.innerHTML);
		expect(new Set(shapes).size).toBe(all.length);
	});
	it("is silent unless named", () => {
		expect(mount(StatusMark, { props: { status: "passed" } }).attributes("aria-hidden")).toBe("true");
		expect(mount(StatusMark, { props: { status: "passed", label: "Passed" } }).attributes("role")).toBe("img");
	});
});

describe("Item", () => {
	it("links by its name, or is one button that can be picked", async () => {
		expect(mount(Item, { props: { title: "A change", href: "/83" } }).get("a").text()).toBe("A change");
		const row = mount(Item, { props: { title: "A change", pick: true, picked: true } });
		expect(row.element.tagName).toBe("BUTTON");
		expect(row.attributes("aria-pressed")).toBe("true");
		await row.trigger("click");
		expect(row.emitted("pick")).toHaveLength(1);
	});
});

describe("PlaceBar", () => {
	it("says which step is this page", () => {
		const wrapper = mount(PlaceBar, { props: { steps: [{ label: "monorepo", href: "/m" }, { label: "Issue 4", href: "/m/4" }] } });
		expect(wrapper.findAll("[aria-current=page]").map((l) => l.text())).toEqual(["Issue 4"]);
	});
});

describe("Page", () => {
	it("switches sides on a phone", async () => {
		const wrapper = mount(Page, { props: { workLabel: "Work, 2 waiting" }, slots: { default: "code", work: "work" } });
		const [main, work] = wrapper.findAll("nav button");
		expect(main!.attributes("aria-pressed")).toBe("true");
		await work!.trigger("click");
		expect(wrapper.emitted("update:side")).toEqual([["work"]]);
	});
});

describe("FileList", () => {
	it("holds minor files back until asked, then moves focus to the first", async () => {
		const files = [{ name: "src", kind: "folder" as const, href: "#s" }, { name: ".editorconfig", kind: "file" as const, href: "#e", minor: true }];
		const wrapper = mount(FileList, { props: { files }, attachTo: document.body });
		expect(wrapper.findAll("tr")).toHaveLength(1);
		await wrapper.get("button").trigger("click");
		await nextTick();
		expect(wrapper.findAll("tr")).toHaveLength(2);
		expect(document.activeElement?.textContent).toBe(".editorconfig");
	});
});

describe("DiffLines", () => {
	const lines: DiffLine[] = [
		{ kind: "same", old: 1, new: 1, text: "a" },
		{ kind: "removed", old: 2, text: "b" },
		{ kind: "added", new: 2, text: "c" },
		{ kind: "skipped", text: "44 lines" },
	];
	it("opens a comment under the line pressed, and says what changed in words", async () => {
		const wrapper = mount(DiffLines, {
			props: { lines, "onUpdate:commenting": (v: string | undefined) => wrapper.setProps({ commenting: v }) },
			slots: { comment: ({ line }: { line: DiffLine }) => `About ${line.text}` },
		});
		await wrapper.get("tr[data-kind=added] button").trigger("click");
		expect(wrapper.text()).toContain("About c");
		expect(wrapper.get("tr[data-kind=added] button").attributes("aria-expanded")).toBe("true");
		expect(wrapper.get("tr[data-kind=removed]").text()).toContain("Removed: ");
		await wrapper.get("tr[data-kind=removed] button").trigger("click");
		expect(wrapper.text()).toContain("About b");
	});
	it("asks for the lines it skipped", async () => {
		const wrapper = mount(DiffLines, { props: { lines } });
		await wrapper.get("button").trigger("click");
		expect(wrapper.emitted("expand")).toEqual([[3]]);
	});
});

describe("LandPanel", () => {
	const check = (status: Check["status"], name = "tartan / test"): Check => ({ name, status, required: true });
	const panel = (checks: Check[], more = {}) => mount(LandPanel, { props: { checks, methods: [{ value: "squash", label: "Squash" }], method: "squash", ...more } });
	it.each([
		["Ready to land", "Land it", [check("passed")], {}],
		["One check to go", "Land when it passes", [check("running")], {}],
		["2 checks to go", "Land when it passes", [check("running"), check("waiting", "e2e")], {}],
		["It lands when tartan / test passes", "Cancel landing", [check("running")], { armed: true }],
		["One check failed", "Land when it passes", [check("failed")], {}],
	])("says %s", (title, action, checks, more) => {
		const wrapper = panel(checks, more);
		expect(wrapper.get("h2").text()).toBe(title);
		expect(wrapper.findAll("button").at(-1)!.text()).toBe(action);
	});
	it("ignores checks main doesn't need, and won't wait on one that failed", () => {
		expect(panel([check("passed"), { name: "docs", status: "failed" }]).get("h2").text()).toBe("Ready to land");
		expect(panel([check("failed")]).findAll("button").at(-1)!.attributes("disabled")).toBeDefined();
	});
});

describe("CommentBox", () => {
	it("sends what was written, and never nothing", async () => {
		const wrapper = mount(CommentBox);
		await wrapper.trigger("submit");
		expect(wrapper.emitted("submit")).toBeUndefined();
		await wrapper.get("textarea").setValue(" Looks right ");
		await wrapper.get("textarea").trigger("keydown", { key: "Enter", ctrlKey: true });
		expect(wrapper.emitted("submit")).toEqual([["Looks right"]]);
	});
});

describe("TaskList", () => {
	it("ticks one task and leaves the rest", async () => {
		const tasks = [{ id: "1", label: "One" }, { id: "2", label: "Two", done: true }];
		const wrapper = mount(TaskList, { props: { modelValue: tasks } });
		const box = wrapper.get("input").element as HTMLInputElement;
		box.click();
		await nextTick();
		expect(wrapper.emitted("toggle")).toEqual([[{ id: "1", label: "One", done: true }]]);
		expect(tasks[0]).toEqual({ id: "1", label: "One" });
	});
});

describe("DataTable", () => {
	it("sorts by what a column holds, then back again", async () => {
		type Row = { name: string; size: number };
		const columns: Column<Row>[] = [{ key: "name", label: "Name" }, { key: "size", label: "Size", sortable: true, numeric: true }];
		const wrapper = mount(DataTable, { props: { columns: columns as never, rows: [{ name: "b", size: 10 }, { name: "a", size: 9 }], rowKey: "name" as never } });
		const names = () => wrapper.findAll("tbody tr").map((r) => r.get("td").text());
		const sort = wrapper.get("th button");
		await sort.trigger("click");
		expect(names()).toEqual(["a", "b"]);
		await sort.trigger("click");
		expect(names()).toEqual(["b", "a"]);
		expect(wrapper.findAll("th")[1]!.attributes("aria-sort")).toBe("descending");
	});
});

describe("the weave", () => {
	it("puts each day in its week, from Monday, ending today", () => {
		const made = cloth({ "2026-12-24": 3, "2026-12-21": 1, "2026-12-20": 25, "2026-12-25": 9 }, 2, new Date("2026-12-24T23:30:00Z"));
		expect(made.total).toBe(29);
		expect(made.days.map((d) => [d.date, d.week, d.weekday, d.weight])).toEqual([["2026-12-20", 0, 6, 4], ["2026-12-21", 1, 0, 1], ["2026-12-24", 1, 3, 2]]);
		expect(made.days[1]!.said).toBe("1 change on 21 December 2026");
	});
	it("starts a month in the first week that ends in it", () => {
		expect(cloth({}, 6, new Date("2026-12-24")).months.map((m) => [m.week, m.name])).toEqual([[0, "Nov"], [2, "Dec"]]);
	});
	it("thickens with the day", () => expect([1, 2, 3, 7, 8, 19, 20, 400].map(weightOf)).toEqual([1, 1, 2, 2, 3, 3, 4, 4]));
});

describe("matches", () => {
	it("finds every word, in any order, in anything the option says", () => {
		const option = { value: "rawkode-cloud", label: "Rawkode Cloud", meta: "Infrastructure" };
		expect(matches(option, "infra raw")).toBe(true);
		expect(matches(option, "raw website")).toBe(false);
		expect(matches(option, "  ")).toBe(true);
	});
});
