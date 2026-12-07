import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import { defineComponent, h, nextTick, ref } from "vue";
import Avatar from "../Avatar.vue";
import Field from "../Field.vue";
import InlineEdit from "../InlineEdit.vue";
import Input from "../Input.vue";

describe("Field", () => {
	it("labels its control and describes it by the error once there is one", async () => {
		const error = ref<string | null>(null);
		const Host = defineComponent(() => () =>
			h(Field, { label: "Title", help: "Short and specific", error: error.value }, { default: (f: Record<string, unknown>) => h(Input, f) }),
		);
		const wrapper = mount(Host);
		const input = wrapper.get("input");
		const label = wrapper.get("label");
		expect(label.attributes("for")).toBe(input.attributes("id"));
		expect(wrapper.get(`#${input.attributes("aria-describedby")}`).text()).toBe("Short and specific");
		expect(input.attributes("aria-invalid")).toBeUndefined();
		error.value = "A title is required";
		await nextTick();
		expect(input.attributes("aria-invalid")).toBe("true");
		expect(wrapper.get(`#${input.attributes("aria-describedby")}`).text()).toBe("A title is required");
		expect(wrapper.get("[role=alert]").text()).toContain("A title is required");
	});
});

describe("InlineEdit", () => {
	it("commits on Enter and restores on Escape", async () => {
		const wrapper = mount(InlineEdit, { props: { modelValue: "Old", label: "Title", "onUpdate:modelValue": (v: string) => wrapper.setProps({ modelValue: v }) } });
		await wrapper.get("[role=button]").trigger("click");
		const input = wrapper.get("input");
		await input.setValue("New title");
		await input.trigger("keydown", { key: "Enter" });
		expect(wrapper.emitted("commit")).toEqual([["New title"]]);
		expect(wrapper.get("[role=button]").text()).toBe("New title");

		await wrapper.get("[role=button]").trigger("click");
		await wrapper.get("input").setValue("Discarded");
		await wrapper.get("input").trigger("keydown", { key: "Escape" });
		expect(wrapper.get("[role=button]").text()).toBe("New title");
		expect(wrapper.emitted("commit")).toHaveLength(1);
	});
	it("refuses to empty a required value", async () => {
		const wrapper = mount(InlineEdit, { props: { modelValue: "Keep", label: "Title", required: true } });
		await wrapper.get("[role=button]").trigger("click");
		await wrapper.get("input").setValue("   ");
		await wrapper.get("input").trigger("keydown", { key: "Enter" });
		expect(wrapper.emitted("commit")).toBeUndefined();
		expect(wrapper.emitted("cancel")).toHaveLength(1);
	});
});

describe("Avatar", () => {
	it("shows initials when there is no picture", () => {
		expect(mount(Avatar, { props: { name: "Ada Lovelace" } }).text()).toBe("AL");
		expect(mount(Avatar, { props: { name: "rawkode" } }).text()).toBe("R");
	});
});
