import { createApp } from "vue";
import { createRouter, createWebHashHistory } from "vue-router";
import "./styles.css";
import App from "./App.vue";

const router = createRouter({
	history: createWebHashHistory(),
	scrollBehavior: () => ({ top: 0 }),
	routes: [
		{ path: "/", component: () => import("./screens/Home.vue") },
		{ path: "/repository", component: () => import("./screens/Repository.vue") },
		{ path: "/project", component: () => import("./screens/Project.vue") },
		{ path: "/file", component: () => import("./screens/File.vue") },
		{ path: "/pull", component: () => import("./screens/PullRequest.vue") },
		{ path: "/issue", component: () => import("./screens/Issue.vue") },
		{ path: "/build", component: () => import("./screens/Build.vue") },
		{ path: "/extension", component: () => import("./screens/Extension.vue") },
		{ path: "/components", component: () => import("./screens/Components.vue") },
		{ path: "/:rest(.*)*", redirect: "/" },
	],
});

createApp(App).use(router).mount("#app");
