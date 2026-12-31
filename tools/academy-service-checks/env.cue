package cuenv

import (
	"path"
	"strings"
	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
	content "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/content:cuenv"
	game_achievements "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/achievements:cuenv"
	game_leaderboard "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard:cuenv"
	game_player_learned_phrases "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases:cuenv"
	game_player_stats "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/player-stats:cuenv"
	game_share_cards "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/games/secrets-of-kubernetes/share-cards:cuenv"
	achievements "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/achievements:cuenv"
	adrs "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/adrs:cuenv"
	brackets "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/brackets:cuenv"
	casting_credits "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/casting-credits:cuenv"
	changelog "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/changelog:cuenv"
	chapters "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/chapters:cuenv"
	collaboration_reviews "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/collaboration-reviews:cuenv"
	courses "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/courses:cuenv"
	email_preferences "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/email-preferences:cuenv"
	emoji_reactions "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/emoji-reactions:cuenv"
	episodes "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/episodes:cuenv"
	leaderboard "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/leaderboard:cuenv"
	news "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/news:cuenv"
	people "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/people:cuenv"
	people_biographies "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/people-biographies:cuenv"
	people_links "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/people-links:cuenv"
	show_hosts "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/show-hosts:cuenv"
	show_seasons "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/show-seasons:cuenv"
	shows "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/shows:cuenv"
	supporters "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/supporters:cuenv"
	technologies "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/technologies:cuenv"
	testimonials "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/testimonials:cuenv"
	transcription_terms "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/transcription-terms:cuenv"
	video_channels "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-channels:cuenv"
	video_collaborations "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-collaborations:cuenv"
	video_guests "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-guests:cuenv"
	video_technologies "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/video-technologies:cuenv"
	videos "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/videos:cuenv"
	watch_history "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/platform/watch-history:cuenv"
)

schema.#Project

// One machine and one frozen install for affected Academy services.
// The checks take their commands from the services. No environment, secret
// or publish task is part of this pipeline.
name:                "academy-service-checks"
displayName:         "Academy service checks"
_ownEnvironment:     true
_ownCloudflareToken: true
_ciSkipBunWorkspace: true

let _t = tasks

ci: pipelines: check: {
	providers: ["tartan"]
	when: {
		branch:      ["main"]
		pullRequest: true
		manual:      true
		// Every task in full, every night: a push runs only what its files changed.
		scheduled: "7 1 * * *"
	}
	continueOnError: true
	tasks: [
		_t."content",
		_t."game-achievements",
		_t."game-leaderboard",
		_t."game-player-learned-phrases",
		_t."game-player-stats",
		_t."game-share-cards",
		_t."achievements",
		_t."adrs",
		_t."brackets",
		_t."casting-credits",
		_t."changelog",
		_t."chapters",
		_t."collaboration-reviews",
		_t."courses",
		_t."email-preferences",
		_t."emoji-reactions",
		_t."episodes",
		_t."leaderboard",
		_t."news",
		_t."people",
		_t."people-biographies",
		_t."people-links",
		_t."show-hosts",
		_t."show-seasons",
		_t."shows",
		_t."supporters",
		_t."technologies",
		_t."testimonials",
		_t."transcription-terms",
		_t."video-channels",
		_t."video-collaborations",
		_t."video-guests",
		_t."video-technologies",
		_t."videos",
		_t."watch-history",
		_t."collaboration-publisher",
		_t."email-service",
		_t."image-service",
		_t."notifications",
		_t."studio-recording-ingest",
		_t."video-thumbnails",
		_t."video-updates",
		_t.identityFlake,
		_t.apiGateway,
		_t.websiteDeployMonitor,
	]
}

// Require the two source tasks to remain shell commands. A change to their
// argument shape must fail validation instead of silently dropping a step.
_services: [string]: {
	// Require a generated migration config except for the two stateless services.
	database: *"migrate" | "none"
	project:  string
	root:     string
	// Files of other projects that its tests or bundles import.
	extra:  *[] | [...string]
	test:   {command: "sh", args: ["-c", string]}
	bundle: {command: "sh", args: ["-c", =~"^bun x cf deploy -m (read-model|write-model|http) --dry-run(\\nbun x cf deploy -m (read-model|write-model|http) --dry-run)*$"]}
}
_services: {
	"content":                     {database: "none", root: "projects/rawkode.academy/content", project: content.name, test: content.tasks.ciTest, bundle: content.tasks.ciDryRun}
	"game-achievements":           {root: "projects/rawkode.academy/games/secrets-of-kubernetes/achievements", project: game_achievements.name, test: game_achievements.tasks.ciTest, bundle: game_achievements.tasks.ciDryRun}
	"game-leaderboard":            {root: "projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard", project: game_leaderboard.name, test: game_leaderboard.tasks.ciTest, bundle: game_leaderboard.tasks.ciDryRun}
	"game-player-learned-phrases": {extra: ["projects/rawkode.academy/games/secrets-of-kubernetes/constants/**"], root: "projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases", project: game_player_learned_phrases.name, test: game_player_learned_phrases.tasks.ciTest, bundle: game_player_learned_phrases.tasks.ciDryRun}
	"game-player-stats":           {root: "projects/rawkode.academy/games/secrets-of-kubernetes/player-stats", project: game_player_stats.name, test: game_player_stats.tasks.ciTest, bundle: game_player_stats.tasks.ciDryRun}
	"game-share-cards":            {database: "none", root: "projects/rawkode.academy/games/secrets-of-kubernetes/share-cards", project: game_share_cards.name, test: game_share_cards.tasks.ciTest, bundle: game_share_cards.tasks.ciDryRun}
	"achievements":                {root: "projects/rawkode.academy/platform/achievements", project: achievements.name, test: achievements.tasks.ciTest, bundle: achievements.tasks.ciDryRun}
	"adrs":                        {root: "projects/rawkode.academy/platform/adrs", project: adrs.name, test: adrs.tasks.ciTest, bundle: adrs.tasks.ciDryRun}
	"brackets":                    {root: "projects/rawkode.academy/platform/brackets", project: brackets.name, test: brackets.tasks.ciTest, bundle: brackets.tasks.ciDryRun}
	"casting-credits":             {root: "projects/rawkode.academy/platform/casting-credits", project: casting_credits.name, test: casting_credits.tasks.ciTest, bundle: casting_credits.tasks.ciDryRun}
	"changelog":                   {root: "projects/rawkode.academy/platform/changelog", project: changelog.name, test: changelog.tasks.ciTest, bundle: changelog.tasks.ciDryRun}
	"chapters":                    {root: "projects/rawkode.academy/platform/chapters", project: chapters.name, test: chapters.tasks.ciTest, bundle: chapters.tasks.ciDryRun}
	"collaboration-reviews":       {root: "projects/rawkode.academy/platform/collaboration-reviews", project: collaboration_reviews.name, test: collaboration_reviews.tasks.ciTest, bundle: collaboration_reviews.tasks.ciDryRun}
	"courses":                     {root: "projects/rawkode.academy/platform/courses", project: courses.name, test: courses.tasks.ciTest, bundle: courses.tasks.ciDryRun}
	"email-preferences":           {root: "projects/rawkode.academy/platform/email-preferences", project: email_preferences.name, test: email_preferences.tasks.ciTest, bundle: email_preferences.tasks.ciDryRun}
	"emoji-reactions":             {root: "projects/rawkode.academy/platform/emoji-reactions", project: emoji_reactions.name, test: emoji_reactions.tasks.ciTest, bundle: emoji_reactions.tasks.ciDryRun}
	"episodes":                    {root: "projects/rawkode.academy/platform/episodes", project: episodes.name, test: episodes.tasks.ciTest, bundle: episodes.tasks.ciDryRun}
	"leaderboard":                 {root: "projects/rawkode.academy/platform/leaderboard", project: leaderboard.name, test: leaderboard.tasks.ciTest, bundle: leaderboard.tasks.ciDryRun}
	"news":                        {root: "projects/rawkode.academy/platform/news", project: news.name, test: news.tasks.ciTest, bundle: news.tasks.ciDryRun}
	"people":                      {root: "projects/rawkode.academy/platform/people", project: people.name, test: people.tasks.ciTest, bundle: people.tasks.ciDryRun}
	"people-biographies":          {root: "projects/rawkode.academy/platform/people-biographies", project: people_biographies.name, test: people_biographies.tasks.ciTest, bundle: people_biographies.tasks.ciDryRun}
	"people-links":                {root: "projects/rawkode.academy/platform/people-links", project: people_links.name, test: people_links.tasks.ciTest, bundle: people_links.tasks.ciDryRun}
	"show-hosts":                  {root: "projects/rawkode.academy/platform/show-hosts", project: show_hosts.name, test: show_hosts.tasks.ciTest, bundle: show_hosts.tasks.ciDryRun}
	"show-seasons":                {root: "projects/rawkode.academy/platform/show-seasons", project: show_seasons.name, test: show_seasons.tasks.ciTest, bundle: show_seasons.tasks.ciDryRun}
	"shows":                       {root: "projects/rawkode.academy/platform/shows", project: shows.name, test: shows.tasks.ciTest, bundle: shows.tasks.ciDryRun}
	"supporters":                  {root: "projects/rawkode.academy/platform/supporters", project: supporters.name, test: supporters.tasks.ciTest, bundle: supporters.tasks.ciDryRun}
	"technologies":                {root: "projects/rawkode.academy/platform/technologies", project: technologies.name, test: technologies.tasks.ciTest, bundle: technologies.tasks.ciDryRun}
	"testimonials":                {root: "projects/rawkode.academy/platform/testimonials", project: testimonials.name, test: testimonials.tasks.ciTest, bundle: testimonials.tasks.ciDryRun}
	"transcription-terms":         {root: "projects/rawkode.academy/platform/transcription-terms", project: transcription_terms.name, test: transcription_terms.tasks.ciTest, bundle: transcription_terms.tasks.ciDryRun}
	"video-channels":              {root: "projects/rawkode.academy/platform/video-channels", project: video_channels.name, test: video_channels.tasks.ciTest, bundle: video_channels.tasks.ciDryRun}
	"video-collaborations":        {root: "projects/rawkode.academy/platform/video-collaborations", project: video_collaborations.name, test: video_collaborations.tasks.ciTest, bundle: video_collaborations.tasks.ciDryRun}
	"video-guests":                {root: "projects/rawkode.academy/platform/video-guests", project: video_guests.name, test: video_guests.tasks.ciTest, bundle: video_guests.tasks.ciDryRun}
	"video-technologies":          {root: "projects/rawkode.academy/platform/video-technologies", project: video_technologies.name, test: video_technologies.tasks.ciTest, bundle: video_technologies.tasks.ciDryRun}
	"videos":                      {root: "projects/rawkode.academy/platform/videos", project: videos.name, test: videos.tasks.ciTest, bundle: videos.tasks.ciDryRun}
	"watch-history":               {root: "projects/rawkode.academy/platform/watch-history", project: watch_history.name, test: watch_history.tasks.ciTest, bundle: watch_history.tasks.ciDryRun}
}

tasks: {
	workspace: schema.#Task & {
		hermetic: false
		dir: from: "module"
		command: "sh"
		args: ["-eu", "-c", """
			cd "$(git rev-parse --show-toplevel)"
			exec sh tools/academy-service-checks/workspace.sh "$@"
			""", "workspace", "\(_apiRoot):wrangler", for _, service in _services {"\(service.root):cf"}, for _, worker in _workers {"\(worker.root):\(worker.binary)"}]
		inputs: [schema.#ModuleFiles & {
			paths: [
				for path in check_inputs.#EveryProject {path},
				for path in check_inputs.#Install {path},
				"tools/academy-service-checks/\(check_inputs.#Code)", "tools/check-inputs/**", "projects/rawkode.academy/codegen/**",
				"cue.mod/**", "env.cue", "projects/env.cue", "projects/rawkode.academy/env.cue",
				"cuenv.lock", "packages/\(check_inputs.#Code)", "flake.nix", "flake.lock", "flakes/**",
			]
		}]
	}
	websiteDeployMonitor: schema.#Task & {
		description: "Run website deploy monitor unit tests"
		hermetic:    false
		dir: from: "module"
		command: "sh"
		args:    ["-eu", "-c", "cd \"$(git rev-parse --show-toplevel)\" && exec bun test tools/website-deploy-monitor/"]
		inputs: [schema.#ModuleFiles & {
			paths: [
				"tools/website-deploy-monitor/\(check_inputs.#Code)",
				"tools/academy-service-checks/env.cue",
				"flake.nix", "flake.lock", "flakes/**",
			]
		}]
	}
	for name, service in _services {
		(name): schema.#Task & {
			hermetic:  false
			dir:       {from: "module", path: service.root}
			dependsOn: [_t.workspace]
			// A service without tests exits successfully from its own shell.
			// Still check each of its Workers and fail on the first bad bundle.
			command: "sh"
			args: ["-eu", "-c", """
				cd "$(git rev-parse --show-toplevel)/\(service.root)"
				(
					\(service.test.args[1])
				)
				bun "$(git rev-parse --show-toplevel)/tools/academy-service-checks/migrations.ts" \(service.database)
				\(strings.Replace(service.bundle.args[1], "bun x cf", "./node_modules/.bin/cf", -1))
				"""]
			inputs: [schema.#ModuleFiles & {
				paths: [
					"\(service.root)/\(check_inputs.#Code)",
					for input in service.extra {input},
					// Each cuenv file glob must match. The parent still exists
					// after a verified mirror workflow is retired.
					"{\(path.Dir(service.root))/env.cue,.github/workflows/\(service.project)-pullrequest.yml}",
				]
			}]
		}
	}
}
