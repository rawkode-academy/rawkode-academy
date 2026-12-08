import {
	integer,
	sqliteTable,
	text,
	uniqueIndex,
} from "drizzle-orm/sqlite-core";

// A season of a show. `showId` is a Show id from the shows service.
export const showSeasonsTable = sqliteTable(
	"show_seasons",
	{
		id: text("id").primaryKey(),
		showId: text("show_id").notNull(),
		number: integer("number").notNull(),
		name: text("name").notNull(),
	},
	(table) => [uniqueIndex("show_seasons_show_number_idx").on(table.showId, table.number)],
);

export type ShowSeason = typeof showSeasonsTable.$inferSelect;

// An episode scheduled in a season. Times are Unix seconds (UTC). The watch,
// replay and lab links stay null until they are confirmed.
export const showSeasonEpisodesTable = sqliteTable(
	"show_season_episodes",
	{
		id: text("id").primaryKey(),
		seasonId: text("season_id")
			.notNull()
			.references(() => showSeasonsTable.id, { onDelete: "cascade" }),
		number: integer("number").notNull(),
		startsAt: integer("starts_at", { mode: "timestamp" }).notNull(),
		endsAt: integer("ends_at", { mode: "timestamp" }).notNull(),
		watchUrl: text("watch_url"),
		replayUrl: text("replay_url"),
		labUrl: text("lab_url"),
	},
	(table) => [
		uniqueIndex("show_season_episodes_season_number_idx").on(
			table.seasonId,
			table.number,
		),
	],
);

export type ShowSeasonEpisode = typeof showSeasonEpisodesTable.$inferSelect;
