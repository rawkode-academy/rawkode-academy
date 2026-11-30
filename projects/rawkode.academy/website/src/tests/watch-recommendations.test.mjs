// From website: node --experimental-vm-modules --test src/tests/watch-recommendations.test.mjs
// Execute the page's actual selection block and render its recommendation branch.
// Collection, player, captions, auth, and live services are never called.
// Entries use the live content layer's shapes: references are
// { collection, id } and technology ids carry no "/index" (legacy "/index"
// references from older data still normalise).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import { transform } from "@astrojs/compiler";
import { experimental_AstroContainer as AstroContainer } from "astro/container";
import * as runtime from "astro/runtime/server/index.js";
import { parse } from "node-html-parser";
import ts from "typescript";

const source = readFileSync(
	new URL("../pages/watch/[...slug].astro", import.meta.url),
	"utf8",
);
const selection = source.slice(
	source.indexOf("const RELATED_VIDEO_LIMIT"),
	source.indexOf("const [hostEntries"),
);
assert(selection.includes("technologyRecommendation"));
const transpile = (input) =>
	ts.transpileModule(input, {
		compilerOptions: {
			target: ts.ScriptTarget.ES2022,
			module: ts.ModuleKind.ESNext,
		},
	}).outputText;
const normalization = readFileSync(
	new URL("../utils/normalize-technology-refs.ts", import.meta.url),
	"utf8",
);
const normalizer = new vm.SourceTextModule(transpile(normalization));
await normalizer.link(() => {
	throw new Error("Unexpected normalizer import");
});
await normalizer.evaluate();

const makeVideo = (slug, changes = {}) => ({
	id: slug,
	data: {
		id: `asset-${slug}`,
		slug,
		title: `Title ${slug}`,
		duration: 65,
		publishedAt: new Date("2025-01-01"),
		technologies: [{ collection: "technologies", id: "first" }],
		show: { collection: "shows", id: "show" },
		...changes,
	},
});
const current = makeVideo("current", {
	technologies: [
		"first",
		{ id: "second/index" },
		{ collection: "technologies", id: "third" },
		"fourth",
		"fifth",
	],
});
const show = { id: "show", data: { name: "Fixture show" } };
async function select(videos, showEntry = show, video = current) {
	const lookups = [];
	const selected = await vm.runInNewContext(
		`(async () => { ${transpile(selection)}; return { showEntry, showRelatedAll, showRelatedVideos, showEpisodeTotal, technologyRecommendation, techEntries }; })()`,
		{
			videos,
			video,
			slug: video.data.slug,
			showEntry,
			normalizeTechnologyReferences:
				normalizer.namespace.normalizeTechnologyReferences,
			getVideoThumbnailUrl: (id) => `https://example.test/${id}.webp`,
			getVideoThumbnailResizedUrl: (id, width) =>
				`https://example.test/${id}-${width}.webp`,
			// One technologies listing (ids carry no "/index"); "missing" has
			// no profile. The page starts it before the selection block runs, so
			// the page's `technologiesPromise` is the listing's result.
			technologiesPromise: (async () => {
				lookups.push("technologies");
				return ["first", "second", "third", "fourth", "fifth"].map((id) => ({
					id,
					collection: "technologies",
					data: { name: id },
				}));
			})(),
		},
	);
	return { ...selected, lookups };
}

async function renderRecommendations(props) {
	const calls = [];
	// The recommendation is the only thing inside the "more to watch" aside.
	const start = source.indexOf("{showEntry && showRelatedVideos.length > 0 ?");
	const markup = source.slice(start, source.indexOf("</div>", start));
	assert(markup.includes("TechnologyVideoSection"));
	const input = `---\nimport ShowVideoSection from "show";\nimport TechnologyVideoSection from "technology";\nconst { showEntry, showRelatedAll, showRelatedVideos, showEpisodeTotal, technologyRecommendation } = Astro.props;\n---\n${markup}`;
	const compiled = await transform(input, {
		filename: "recommendations.astro",
	});
	assert.deepEqual(compiled.diagnostics, []);
	const context = vm.createContext({ URL });
	const stub = (kind) =>
		runtime.createComponent((_, props) => {
			calls.push({ kind, props });
			return runtime.render(
				['<section data-recommendation="', '">', "</section>"],
				kind,
				props.videos.map((video) =>
					runtime.render(
						['<a href="/watch/', '">', "</a>"],
						video.slug,
						video.title,
					),
				),
			);
		});
	const mocks = {
		"astro/runtime/server/index.js": { ...runtime, createMetadata: () => ({}) },
		show: { default: stub("show") },
		technology: { default: stub("technology") },
	};
	const module = new vm.SourceTextModule(transpile(compiled.code), { context });
	await module.link((specifier) => {
		const exports = mocks[specifier];
		assert(exports, `Unexpected import ${specifier}`);
		return new vm.SyntheticModule(
			Object.keys(exports),
			function () {
				for (const [key, value] of Object.entries(exports))
					this.setExport(key, value);
			},
			{ context },
		);
	});
	await module.evaluate();
	const container = await AstroContainer.create();
	const html = await container.renderToString(module.namespace.default, {
		props,
	});
	return { calls, dom: parse(html) };
}

test("one show section wins, capped at six newest, without reading technology recommendations", async () => {
	const alternatives = Array.from({ length: 9 }, (_, i) =>
		makeVideo(`show-${i}`, {
			show:
				i % 2
					? { id: "show/index" } // legacy reference shape
					: { collection: "shows", id: "show" },
			publishedAt: new Date(`2025-01-${String(i + 1).padStart(2, "0")}`),
		}),
	);
	for (const video of alternatives)
		Object.defineProperty(video.data, "technologies", {
			get() {
				throw new Error("Technology recommendations must be skipped");
			},
		});
	const selected = await select([current, ...alternatives]);
	assert.equal(selected.showRelatedAll.length, 9);
	assert.equal(selected.technologyRecommendation, null);
	assert.deepEqual(
		Array.from(selected.showRelatedVideos, (video) => video.slug),
		["show-8", "show-7", "show-6", "show-5", "show-4", "show-3"],
	);
	assert.equal(
		selected.techEntries.length,
		5,
		"All technology profiles still resolve for chips",
	);
	const { dom, calls } = await renderRecommendations(selected);
	assert.equal(dom.querySelectorAll("section").length, 1);
	assert.equal(dom.querySelectorAll("a").length, 6);
	assert.equal(calls[0].kind, "show");
	// The label counts what the show page lists: every published episode,
	// the one being watched included.
	assert.equal(selected.showEpisodeTotal, 10);
	assert.equal(calls[0].props.totalVideos, 10);
	// A scheduled stream is not an episode yet, so it is not counted.
	const upcoming = makeVideo("current", {
		publishedAt: new Date("2999-01-01"),
		technologies: [],
	});
	assert.equal(
		(await select([upcoming, ...alternatives], show, upcoming))
			.showEpisodeTotal,
		9,
	);
});

test("fallback chooses only the first declared technology with published alternatives", async () => {
	const alternatives = Array.from({ length: 8 }, (_, i) =>
		makeVideo(`second-${i}`, {
			show: undefined,
			technologies: [{ id: "second/index" }],
			publishedAt: new Date(`2025-01-${String(i + 1).padStart(2, "0")}`),
		}),
	);
	const selected = await select([
		current,
		makeVideo("later-technology", { show: undefined, technologies: ["third"] }),
		...alternatives,
	]);
	assert.equal(selected.showRelatedVideos.length, 0);
	assert.equal(selected.technologyRecommendation.technology.id, "second");
	// Eight alternatives plus the published video being watched.
	assert.equal(selected.technologyRecommendation.totalVideos, 9);
	assert.equal(selected.technologyRecommendation.videos.length, 6);
	assert.equal(selected.technologyRecommendation.videos[0].slug, "second-7");
	const { dom, calls } = await renderRecommendations(selected);
	assert.equal(dom.querySelectorAll("section").length, 1);
	assert.equal(dom.querySelectorAll("a").length, 6);
	assert.equal(calls[0].kind, "technology");
});

test("current and future videos cannot become recommendations or inflate totals", async () => {
	const future = ["recorded", "live"].map((type) =>
		makeVideo(`future-${type}`, { type, publishedAt: new Date("2999-01-01") }),
	);
	const eligible = makeVideo("published", { show: undefined });
	const selected = await select([current, ...future, eligible]);
	assert.equal(selected.showRelatedAll.length, 0);
	assert.equal(selected.technologyRecommendation.totalVideos, 2);
	assert.equal(selected.technologyRecommendation.videos[0].slug, "published");
	const none = await select([current, ...future]);
	assert.equal(none.technologyRecommendation, null);
	assert.equal(
		(await renderRecommendations(none)).dom.querySelectorAll("section").length,
		0,
	);
});

test("missing show/technology and empty catalogs stay safe without changing caller data", async () => {
	const video = makeVideo("current", { technologies: ["missing", "second"] });
	const alternatives = [
		video,
		makeVideo("published", { technologies: ["second"], show: undefined }),
	];
	Object.freeze(alternatives);
	const selected = await select(alternatives, null, video);
	assert.equal(selected.technologyRecommendation.technology.id, "second");
	assert.equal(alternatives[0], video);
	assert.equal(selected.techEntries.length, 1);
	const empty = await select(
		[makeVideo("current", { technologies: [] })],
		null,
		makeVideo("current", { technologies: [] }),
	);
	assert.equal(empty.technologyRecommendation, null);
});

test("breadcrumb status exists only for actual live/upcoming states; page remains valid Astro", async () => {
	const status = source.match(/const watchStatusLabel = [\s\S]*?;/)?.[0];
	assert(status);
	for (const [isLiveNow, isUpcomingLive, expected] of [
		[true, false, "Live now"],
		[false, true, "Upcoming"],
		[false, false, null],
	]) {
		assert.equal(
			vm.runInNewContext(`${status}\nwatchStatusLabel`, {
				isLiveNow,
				isUpcomingLive,
			}),
			expected,
		);
	}
	assert(source.includes("{watchStatusLabel && <span"));
	assert(
		!/On demand|getVideosForTechnology|suggestedVideoSlugs|videosPerTechnology|technologiesWithVideos/.test(
			source,
		),
	);
	assert(source.includes("techEntries.map((tech) =>"));
	// Live content layer: no build-time collections, no hand-written CDN
	// headers; only a mounted live gate opts out (a past live session renders
	// like a recording), everything else is tagged and cached.
	assert(
		/if \(shouldMountLiveGate\) \{[\s\S]*?disableContentCache\(Astro\);[\s\S]*?\} else \{[\s\S]*?setContentCache\(Astro,/.test(
			source,
		),
	);
	assert(
		!source.includes('video.data.type === "live") {\n\tdisableContentCache'),
	);
	assert(!source.includes("astro:content"));
	assert(source.includes('from "@/lib/live-content"'));
	// The only hand-written header is the browser no-store on live sessions
	// (the cache provider only emits CDN headers).
	assert(!/CDN-Cache-Control|Cache-Tag/.test(source));
	assert.deepEqual(source.match(/headers\.set\("Cache-Control", "[^"]*"\)/g), [
		'headers.set("Cache-Control", "no-store")',
	]);
	assert(
		/disableContentCache\(Astro\);\s*Astro\.response\.headers\.set\("Cache-Control", "no-store"\);/.test(
			source,
		),
	);
	assert(
		/setContentCache\(Astro, \{\s*entries: \[video, showEntry, \.\.\.techEntries, \.\.\.hostEntries, \.\.\.coHostEntries, \.\.\.guestEntries\],\s*collections: \["videos", "articles", "courses", "learningPaths"\],/.test(
			source,
		),
	);
	assert.deepEqual(
		(await transform(source, { filename: "watch/[...slug].astro" }))
			.diagnostics,
		[],
	);
});

test("workbench notes: reactions close the notes beside comments, with a sized fallback", () => {
	const template = source.slice(0, source.lastIndexOf("<script>"));
	const about = template.slice(
		template.indexOf('aria-labelledby="watch-detail-about-heading"'),
		template.indexOf("video.data.whatYouWillLearn.length > 0"),
	);
	assert(!about.includes("VideoReactions"));
	const transcript = template.indexOf("<VideoTranscript");
	const discussion = template.indexOf("<div class={watch.discussion}>");
	const reactions = template.indexOf("<VideoReactions server:defer");
	const comments = template.indexOf("<VideoContentTabs");
	assert(transcript > 0);
	assert(transcript < discussion && discussion < reactions);
	assert(reactions < comments);
	assert.equal(template.match(/<VideoReactions\b/g).length, 1);
	// The deferred island's placeholder holds the row's height.
	assert.match(
		template,
		/<VideoReactions server:defer videoId=\{video\.data\.slug\}>\s*<div slot="fallback" class=\{watch\.reactions\} aria-hidden="true" \/>\s*<\/VideoReactions>/,
	);
});

test("copy link announces its result and jumps only scroll to a player that is out of view", () => {
	const template = source.slice(0, source.lastIndexOf("<script>"));
	const script = source.slice(source.lastIndexOf("<script>"));
	// An empty live region right after the button on the server.
	assert.match(
		template,
		/data-copy-link-label>Copy link<\/span>\s*<\/button>\s*<span class="sr-only" role="status" data-copy-link-status><\/span>/,
	);
	assert.match(
		script,
		/copyStatus\.textContent = result;[\s\S]*copyStatus\.textContent = "";/,
	);
	const seek = script.slice(
		script.indexOf("function seekTo"),
		script.indexOf("for (const link of"),
	);
	// Visible (pinned pane or docked strip): seek in place, no scroll.
	assert.match(
		seek,
		/if \(r\.bottom > 0 && r\.top < window\.innerHeight\) return true;[\s\S]*scrollIntoView/,
	);
	assert.match(
		seek,
		/behavior: matchMedia\("\(prefers-reduced-motion: reduce\)"\)\.matches\s*\? "auto"\s*: "smooth"/,
	);
	assert(!seek.includes('block: "center"'));
	// The chapter being played is marked for assistive technology too.
	assert.match(
		template,
		/<ol class=\{watch\.chapterList\} data-watch-chapters>/,
	);
	assert.match(script, /setAttribute\("aria-current", "true"\)/);
	assert.match(script, /removeAttribute\("aria-current"\)/);
});

test("the pinned pane has a measured fallback and the scheduled start uses the Academy date form", () => {
	const template = source.slice(0, source.lastIndexOf("<script>"));
	const script = source.slice(source.lastIndexOf("<script>"));
	// The route runs the shipped fitter against the bench it renders.
	assert.match(
		script,
		/import \{ fitWatchPane \} from "@\/lib\/watch-pane-fit";/,
	);
	assert.match(script, /if \(bench\) fitWatchPane\(bench\);/);
	assert.match(template, /class=\{watch\.bench\}\s+data-watch-bench/);
	const fitter = readFileSync(
		new URL("../lib/watch-pane-fit.ts", import.meta.url),
		"utf8",
	);
	assert(fitter.includes('bench.dataset.paneFlow = "all"'));
	assert(fitter.includes('bench.dataset.paneFlow = "more"'));
	// It never observes the block whose size its own attribute changes.
	assert.equal(fitter.match(/\.observe\(/g).length, 1);
	assert(fitter.includes("observer?.observe(hero)"));
	const recipe = readFileSync(
		new URL(
			"../../../../../packages/design-system/src/recipes/academyWatch.ts",
			import.meta.url,
		),
		"utf8",
	);
	// Every pin rule yields to the attribute; the player's budget does not.
	const pinned = recipe.match(/"&\[data-pin\][^"]*"/g);
	assert.equal(pinned.length, 11);
	for (const selector of pinned) {
		if (selector === '"&[data-pin]"') continue;
		assert(
			selector.startsWith('"&[data-pin]:not([data-pane-flow]) > [data-watch-'),
			selector,
		);
	}
	assert.equal(pinned.filter((s) => s === '"&[data-pin]"').length, 4);
	// A richer tier starts where the full-width player still fits, so the
	// player never narrows as the viewport gets taller: each tier's start is
	// its `--watch-rest` plus the 619px player's height, on a 0.25rem step.
	const tiers = [
		...recipe.matchAll(
			/\(min-height: ([\d.]+)rem\)[^{]*\{\s*(?:\/\/[^\n]*\n\s*)*"&\[data-pin\]": \{ "--watch-rest": "([\d.]+)rem" \}/g,
		),
	].map(([, from, rest]) => [Number(from), Number(rest)]);
	assert.deepEqual(tiers, [
		[46, 30.5],
		[54, 31.5],
		[59.5, 37.5],
		[63.75, 41.75],
	]);
	for (const [from, rest] of tiers.slice(1)) {
		const fits = Math.ceil((rest + (619 * 9) / 16 / 16) * 4) / 4;
		assert(from >= fits, `${from}rem starts before ${fits}rem`);
	}
	// The pinned block keeps its end border: the seam is one unbroken rule.
	assert(!recipe.includes('borderInlineEndColor: "transparent"'));
	assert.match(
		recipe,
		/"&\[data-pane-flow=all\] \[data-watch-pane-sticky\]": \{\s*position: "static",\s*overflow: "visible",\s*\}/,
	);
	// The notice: one date form, following the reader's zone.
	assert(
		source.includes("const scheduled = localDateTime(video.data.publishedAt);"),
	);
	assert(!/\blocalTime\(/.test(source));
	assert.match(
		template,
		/Join us on <time \{\.\.\.scheduled\.attrs\}>\{scheduled\.text\}<\/time>\./,
	);
});
