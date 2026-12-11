import rss from "@astrojs/rss";
import type { APIContext } from "astro";
import {
	escapeAttribute,
	normalizeSiteUrl,
	renderAndSanitizeArticles,
	rssCreator,
	rssNamespaces,
	rssSelfLink,
	rssThumbnail,
	withRssMimeType,
} from "../../../lib/feed-utils";
import { getPublishedVideos } from "@/lib/content";
import { createLogger } from "@/lib/logger";
import { getVideoThumbnailJpegUrl } from "@/lib/video-thumbnail";
import { isNewsPublished } from "@/lib/news-publication";
import {
	type ContentEntry,
	getCollection,
	getEntries,
	setContentCache,
} from "@/lib/live-content";

import type { RSSFeedItem } from "@astrojs/rss";

const logger = createLogger("feeds");

export const prerender = true;

export async function GET(context: APIContext) {
	const now = new Date();
	const site = normalizeSiteUrl(context.site);

	const [articles, videos, technologies, news] = await Promise.all([
		getCollection("articles"),
		// Published videos only, like the videos feeds: a scheduled stream
		// must not lead the feed with a future date.
		getPublishedVideos(),
		getCollection("technologies"),
		getCollection("news", ({ data }) => isNewsPublished(data.publishedAt, now)),
	]);

	const authorEntries: ContentEntry<"people">[] = [];

	const techName = new Map(
		technologies.map((t) => [t.id, t.data.name] as const),
	);

	// Render all articles in parallel for better performance
	const renderedContent = await renderAndSanitizeArticles(articles, site);

	// Add articles with rendered content
	const articleItems = (
		await Promise.all(
			articles.map(async (article): Promise<RSSFeedItem | null> => {
				const title = (article.data.title || "").trim();
				const description = (article.data.description || "").trim();

				if (!title || !description) {
					logger.warn(
						`Skipping article with missing title or description: ${article.id}`,
					);
					return null;
				}

				const renderResult = renderedContent.get(article.id);
				const authors = await getEntries(article.data.authors);
				authorEntries.push(...authors);

				const item: RSSFeedItem = {
					title,
					description,
					pubDate: new Date(article.data.publishedAt),
					link: `/read/${article.id}`,
					categories: [],
					customData: rssCreator(authors.map((author) => author.data.name)),
				};
				if (renderResult?.content) {
					item.content = renderResult.content;
				}
				return item;
			}),
		)
	).filter((item): item is RSSFeedItem => item !== null);

	// Add videos (no content rendering needed for videos)
	const videoItems = videos
		.map((video): RSSFeedItem | null => {
			const title = (video.data.title || "").trim();
			const description = (video.data.description || "").trim();

			if (!title || !description) {
				logger.warn(
					`Skipping video with missing title or description: ${video.id}`,
				);
				return null;
			}

			const duration =
				typeof video.data.duration === "number" ? video.data.duration : null;

			// Technology references carry ids without "/index".
			const categories = video.data.technologies
				.map((technology) => techName.get(technology.id) || technology.id)
				.filter((cat) => typeof cat === "string" && cat.length > 0);

			const item: RSSFeedItem = {
				title,
				description,
				pubDate: new Date(video.data.publishedAt),
				link: `/watch/${video.data.slug}`,
				categories,
			};

			const itunesImageUrl = getVideoThumbnailJpegUrl(site, video.data.id);
			item.customData = rssThumbnail(itunesImageUrl);
			if (duration) {
				item.customData += `
				<itunes:duration>${Math.floor(duration / 60)}:${(duration % 60).toString().padStart(2, "0")}</itunes:duration>
				<itunes:image href="${escapeAttribute(itunesImageUrl)}" />
			`;
			}

			return item;
		})
		.filter((item): item is RSSFeedItem => item !== null);

	// Add news (lightweight - description is the body)
	const newsItems = (
		await Promise.all(
			news.map(async (story): Promise<RSSFeedItem | null> => {
				const title = (story.data.title || "").trim();
				const description = (story.data.description || "").trim();
				if (!title || !description) {
					logger.warn(
						`Skipping news story with missing title or description: ${story.id}`,
					);
					return null;
				}
				const authors = await getEntries(story.data.authors);
				authorEntries.push(...authors);
				const item: RSSFeedItem = {
					title,
					description,
					pubDate: new Date(story.data.publishedAt),
					link: `/news/${story.id}`,
					categories: [...(story.data.technologies ?? [])],
					customData: rssCreator(authors.map((author) => author.data.name)),
				};
				return item;
			}),
		)
	).filter((item): item is RSSFeedItem => item !== null);

	// Combine all items
	const items = [...articleItems, ...videoItems, ...newsItems];

	// Sort all items by date desc
	items.sort((a, b) => {
		const aTime = a.pubDate instanceof Date ? a.pubDate.getTime() : 0;
		const bTime = b.pubDate instanceof Date ? b.pubDate.getTime() : 0;
		return bTime - aTime;
	});

	await setContentCache(context, {
		entries: authorEntries,
		collections: ["articles", "videos", "news", "technologies"],
	});

	return withRssMimeType(
		await rss({
			title: "Rawkode Academy - All Content",
			description:
				"Latest articles, news, and videos from Rawkode Academy covering Cloud Native, DevOps, and Modern Software Development",
			site,
			trailingSlash: false,
			items,
			customData: `<language>en-us</language>${rssSelfLink(`${site}/api/feeds/all.xml`)}`,
			stylesheet: false,
			xmlns: {
				itunes: "http://www.itunes.com/dtds/podcast-1.0.dtd",
				...rssNamespaces,
			},
		}),
	);
}
