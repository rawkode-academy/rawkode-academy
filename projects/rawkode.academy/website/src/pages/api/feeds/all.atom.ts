import type { APIContext } from "astro";
import {
	type ContentEntry,
	getCollection,
	getEntries,
	setContentCache,
} from "@/lib/live-content";
import {
	DEFAULT_FEED_AUTHOR,
	escapeAttribute,
	escapeCdata,
	escapeXml,
	getImageMimeType,
	normalizeSiteUrl,
	renderAndSanitizeArticles,
} from "../../../lib/feed-utils";
import { getPublishedVideos } from "@/lib/content";
import { getVideoThumbnailUrl } from "@/lib/video-thumbnail";
import { isNewsPublished } from "@/lib/news-publication";

interface AtomEntry {
	title: string;
	description: string;
	url: string;
	published: string;
	updated: string;
	categories: string[];
	author?: string;
	thumbnail?: string;
	duration?: number;
	type: "article" | "video" | "news";
	content?: string;
}

export const prerender = true;

export async function GET(context: APIContext) {
	const now = new Date();
	const [articles, videos, technologies, news] = await Promise.all([
		getCollection("articles"),
		// Published videos only, like the videos feeds: a scheduled stream
		// must not lead the feed or push its <updated> into the future.
		getPublishedVideos(),
		getCollection("technologies"),
		getCollection("news", ({ data }) => isNewsPublished(data.publishedAt, now)),
	]);

	const techName = new Map(
		technologies.map((t) => [t.id, t.data.name] as const),
	);

	const site = normalizeSiteUrl(context.site);
	const feedUrl = `${site}/api/feeds/all.atom`;

	// Render all articles in parallel for better performance
	const renderedContent = await renderAndSanitizeArticles(articles, site);

	const entries: AtomEntry[] = [];
	const authorEntries: ContentEntry<"people">[] = [];

	// Add articles with rendered content
	await Promise.all(
		articles.map(async (article) => {
			const renderResult = renderedContent.get(article.id);
			const authors = await getEntries(article.data.authors);
			authorEntries.push(...authors);

			entries.push({
				title: article.data.title,
				description: article.data.description,
				url: `${site}/read/${article.id}`,
				published: new Date(article.data.publishedAt).toISOString(),
				updated: article.data.updatedAt
					? new Date(article.data.updatedAt).toISOString()
					: new Date(article.data.publishedAt).toISOString(),
				categories: [],
				author: authors.map((author) => author.data.name).join(", "),
				type: "article",
				...(renderResult?.content && { content: renderResult.content }),
			});
		}),
	);

	// Add videos
	videos.forEach((video) => {
		const entry: AtomEntry = {
			title: video.data.title,
			description: video.data.description,
			url: `${site}/watch/${video.data.slug}`,
			published: new Date(video.data.publishedAt).toISOString(),
			updated: new Date(video.data.publishedAt).toISOString(),
			categories: video.data.technologies.map(
				(technology) => techName.get(technology.id) || technology.id,
			),
			thumbnail: getVideoThumbnailUrl(video.data.id),
			type: "video",
		};
		if (typeof video.data.duration === "number") {
			entry.duration = video.data.duration;
		}
		entries.push(entry);
	});

	// Add news stories
	await Promise.all(
		news.map(async (story) => {
			const authors = await getEntries(story.data.authors);
			authorEntries.push(...authors);
			entries.push({
				title: story.data.title,
				description: story.data.description,
				url: `${site}/news/${story.id}`,
				published: new Date(story.data.publishedAt).toISOString(),
				updated: new Date(story.data.publishedAt).toISOString(),
				categories: [...(story.data.technologies ?? [])],
				author: authors.map((author) => author.data.name).join(", "),
				type: "news",
			});
		}),
	);

	// Sort all entries by published date desc
	entries.sort(
		(a, b) => new Date(b.published).getTime() - new Date(a.published).getTime(),
	);

	// Get the most recent update time
	const lastUpdated =
		entries.length > 0
			? entries[0]?.updated || new Date().toISOString()
			: new Date().toISOString();

	const atomFeed = `<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
	<title>Rawkode Academy - All Content</title>
	<subtitle>Latest articles, news, and videos from Rawkode Academy covering Cloud Native, DevOps, and Modern Software Development</subtitle>
	<link href="${escapeAttribute(feedUrl)}" rel="self" type="application/atom+xml"/>
	<link href="${escapeAttribute(site)}" rel="alternate" type="text/html"/>
	<id>${escapeXml(`${site}/`)}</id>
	<updated>${lastUpdated}</updated>
	<author><name>${escapeXml(DEFAULT_FEED_AUTHOR)}</name></author>
	<generator>Astro</generator>
${entries
	.map((entry) => {
		const content =
			entry.type === "article" && entry.content
				? entry.content
				: entry.type === "video" && entry.thumbnail
					? `<img src="${escapeAttribute(entry.thumbnail)}" alt="${escapeAttribute(entry.title)}" /><p>${escapeXml(entry.description)}</p>${
							entry.duration
								? `<p>Duration: ${Math.floor(entry.duration / 60)}:${(
										entry.duration % 60
									)
										.toString()
										.padStart(2, "0")}</p>`
								: ""
						}`
					: escapeXml(entry.description);

		return `	<entry>
		<title><![CDATA[${escapeCdata(entry.title)}]]></title>
		<link href="${escapeAttribute(entry.url)}" rel="alternate" type="text/html"/>
		${
			entry.thumbnail
				? `<link href="${escapeAttribute(entry.thumbnail)}" rel="enclosure" type="${escapeAttribute(getImageMimeType(entry.thumbnail))}"/>`
				: ""
		}
		<id>${escapeXml(entry.url)}</id>
		<published>${entry.published}</published>
		<updated>${entry.updated}</updated>
		<summary><![CDATA[${escapeCdata(entry.description)}]]></summary>
		<content type="html"><![CDATA[${escapeCdata(content)}]]></content>
		${entry.author ? `<author><name>${escapeXml(entry.author)}</name></author>` : ""}
		${entry.categories
			.map((cat) => {
				const name = escapeAttribute(cat);
				return `<category term="${name}" label="${name}"/>`;
			})
			.join("\n\t\t")}
	</entry>`;
	})
	.join("\n")}
</feed>`;

	await setContentCache(context, {
		entries: authorEntries,
		collections: ["articles", "videos", "news", "technologies"],
	});

	return new Response(atomFeed, {
		headers: {
			"Content-Type": "application/atom+xml; charset=utf-8",
		},
	});
}
