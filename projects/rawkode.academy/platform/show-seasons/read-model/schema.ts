import type { D1Database } from "@cloudflare/workers-types";
import schemaBuilder from "@pothos/core";
import directivesPlugin from "@pothos/plugin-directives";
import federationPlugin from "@pothos/plugin-federation";
import { asc, eq } from "drizzle-orm";
import { drizzle } from "drizzle-orm/d1";
import type { GraphQLSchema } from "graphql";
import * as s from "../data-model/schema";

export interface PothosTypes {
	Context: Record<string, unknown>;
	// Fields are non-null unless they opt out with nullable: true.
	DefaultFieldNullability: false;
}

const subgraph = {
	linkUrl: "https://specs.apollo.dev/federation/v2.6",
	federationDirectives: ["@key"],
};

const seasons = s.showSeasonsTable;
const episodes = s.showSeasonEpisodesTable;

export const getSchema = (env: { DB: D1Database }): GraphQLSchema => {
	const db = drizzle(env.DB, { schema: s });
	const builder = new schemaBuilder<PothosTypes>({
		plugins: [directivesPlugin, federationPlugin],
		defaultFieldNullability: false,
	});

	const EpisodeRef = builder.objectRef<s.ShowSeasonEpisode>("ShowSeasonEpisode");
	builder.objectType(EpisodeRef, {
		fields: (t) => ({
			id: t.exposeID("id"),
			number: t.exposeInt("number"),
			startsAt: t.string({ resolve: (r) => r.startsAt.toISOString() }),
			endsAt: t.string({ resolve: (r) => r.endsAt.toISOString() }),
			watchUrl: t.string({ nullable: true, resolve: (r) => r.watchUrl }),
			replayUrl: t.string({ nullable: true, resolve: (r) => r.replayUrl }),
			labUrl: t.string({ nullable: true, resolve: (r) => r.labUrl }),
		}),
	});

	const SeasonRef = builder.objectRef<s.ShowSeason>("ShowSeason");
	builder.objectType(SeasonRef, {
		fields: (t) => ({
			id: t.exposeID("id"),
			showId: t.exposeString("showId"),
			number: t.exposeInt("number"),
			name: t.exposeString("name"),
			episodes: t.field({
				type: [EpisodeRef],
				resolve: (season) =>
					db
						.select()
						.from(episodes)
						.where(eq(episodes.seasonId, season.id))
						.orderBy(asc(episodes.number))
						.all(),
			}),
		}),
	});

	builder.asEntity(SeasonRef, {
		key: builder.selection<{ id: string }>("id"),
		resolveReference: (ref) =>
			db.select().from(seasons).where(eq(seasons.id, ref.id)).get(),
	});

	builder.queryType({
		fields: (t) => ({
			// Every show's seasons, ordered by show then season number.
			showSeasons: t.field({
				type: [SeasonRef],
				resolve: () =>
					db
						.select()
						.from(seasons)
						.orderBy(asc(seasons.showId), asc(seasons.number))
						.all(),
			}),
		}),
	});

	return builder.toSubGraphSchema(subgraph);
};
