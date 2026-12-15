package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
)

schema.#Project

name:        "dern"
displayName: "Dern"
group:       "Applications"

// Tools (Rust, Node 24, jq, cargo-deny, cargo-fuzz, Flutter, JDK 17, the
// Android SDK and NDK, cargo-ndk and bundletool) come from flake.nix, locally
// and in CI.

// playRelease reads the Android upload key and the Play publisher service
// account from Infisical via GitHub OIDC (`labels: ["infisical"]`). No other
// task is labelled "infisical", so no other job requests an Infisical token.
_ciInfisicalOidc: true

_dernSecret: _infisicalSecret & {secretPath: "/projects/dern"}

// Dern uses no Cloudflare API, so it opts out of the repository's Cloudflare
// tokens: no context resolves CLOUDFLARE_API_TOKEN for any Dern task.
_ownCloudflareToken: true

// Nor does it use the repository's shared environment, so `-e production`
// resolves no Cloudflare variable and no 1Password reference for Dern.
_ownEnvironment: true

env: {}

// Dern is outside the Bun workspace (the root package.json excludes it) and no
// task uses Bun, so its jobs skip the workspace's `bun install`.
_ciSkipBunWorkspace: true

// The release job holds the upload key and the Play credentials, so it never
// mounts the repository's shared /nix volume, which pull request jobs write.
// Every other Dern job keeps the cache.
_ciNixCacheTasks: [for name, _ in tasks if name != "playRelease" {name}]

let _t = tasks

let _rust = [
	"Cargo.toml",
	"Cargo.lock",
	"rustfmt.toml",
	"crates/**",
	"flake.nix",
	"flake.lock",
	"env.cue",
]

// The sources of the shared Android Kotlin (apps/android). Listed path by path
// rather than as apps/android/** so that what scripts/android.sh and Gradle
// write there (platform/src/main/jniLibs, with a debug libdern_mobile.so of
// hundreds of megabytes, and every build directory, with the generated UniFFI
// bindings) never feeds the input hash. A new module or source set adds its
// sources here.
let _androidSources = [
	"apps/android/build.gradle.kts",
	"apps/android/settings.gradle.kts",
	"apps/android/gradle.properties",
	"apps/android/gradlew",
	"apps/android/gradlew.bat",
	"apps/android/gradle/**",
	"apps/android/core/security/build.gradle.kts",
	"apps/android/core/security/src/**",
	"apps/android/core/ui/build.gradle.kts",
	"apps/android/core/ui/src/**",
	"apps/android/lint-rules/build.gradle.kts",
	"apps/android/lint-rules/src/**",
	"apps/android/lint.xml",
	"apps/android/platform/build.gradle.kts",
	"apps/android/platform/proguard-rules.pro",
	"apps/android/platform/src/main/AndroidManifest.xml",
	"apps/android/platform/src/main/kotlin/**",
	"apps/android/platform/src/main/res/**",
	"apps/android/platform/src/stub/**",
	"apps/android/platform/src/test/**",
	"apps/android/platform/src/uniffi/**",
]

// The native app's own modules: the repository over DernClient (core/data),
// the feature screens and the app that wires them to :platform. The Flutter
// release never builds them, so they feed the android check only. Every
// feature module matches, so a new one needs no change here.
let _nativeAndroidSources = [
	"apps/android/core/data/build.gradle.kts",
	"apps/android/core/data/src/**",
	"apps/android/feature/*/build.gradle.kts",
	"apps/android/feature/*/src/**",
	"apps/android/app/build.gradle.kts",
	"apps/android/app/proguard-rules.pro",
	"apps/android/app/src/**",
]

// The shared Android Kotlin and the Flutter Android shell that builds it, with
// the scripts that bundle dern-mobile and check them.
let _androidInputs = list.Concat([
	_androidSources,
	_nativeAndroidSources,
	[
		"apps/flutter/android/**",
		"scripts/android.sh",
		"scripts/android-signer.test.mjs",
		"scripts/android-single-copy.test.mjs",
		"scripts/android-secret-release.test.mjs",
		"scripts/android-conformance.test.mjs",
		"scripts/android-verify-bundle.sh",
		"scripts/android-verify-bundle.test.mjs",
		"scripts/client-crypto.test.mjs",
		"docs/android-conformance.md",
		"docs/client-conformance.md",
		"scripts/publish-play.mjs",
		"scripts/publish-play.test.mjs",
	],
])

// The Play release builds the native app's Android App Bundle (apps/android)
// with dern-mobile bundled, checks it and uploads it. The Flutter app no longer
// feeds it; its emergency releases come from the flutter-maintenance branch.
let _playInputs = list.Concat([
	_rust,
	_androidSources,
	_nativeAndroidSources,
	[
		"scripts/android.sh",
		"scripts/android-verify-bundle.sh",
		"scripts/android-verify-bundle.test.mjs",
		"scripts/publish-play.mjs",
		"scripts/publish-play.test.mjs",
		"scripts/publish-play.sh",
	],
])

// cuenv sets a task's env itself, so a GitHub expression there arrives
// unexpanded. Pass the manual inputs, and the version floor and upload
// certificate fingerprint (non-secret repository variables), through the job
// environment instead. Each value is checked against its expected form before
// it is written, so none can add a line to $GITHUB_ENV.
let _playInputsStep = {
	name: "Pass Play release inputs"
	env: {
		INPUT_TRACK:                "${{ inputs.track || 'beta' }}"
		INPUT_STATUS:               "${{ inputs.status || 'auto' }}"
		INPUT_MODE:                 "${{ inputs.mode || 'validate-only' }}"
		DERN_VERSION_CODE_FLOOR:    "${{ vars.DERN_VERSION_CODE_FLOOR }}"
		ANDROID_UPLOAD_CERT_SHA256: "${{ vars.ANDROID_UPLOAD_CERT_SHA256 }}"
	}
	run: """
		set -euo pipefail
		check() {
		  if [[ ! "$2" =~ $3 ]]; then
		    echo "::error::$1 is not set or malformed" >&2
		    exit 1
		  fi
		}
		check track "$INPUT_TRACK" '^(internal|alpha|beta|production|cutover)$'
		check status "$INPUT_STATUS" '^(auto|completed|draft)$'
		check mode "$INPUT_MODE" '^(validate-only|publish)$'
		check DERN_VERSION_CODE_FLOOR "$DERN_VERSION_CODE_FLOOR" '^[0-9]+$'
		check ANDROID_UPLOAD_CERT_SHA256 "$ANDROID_UPLOAD_CERT_SHA256" '^[0-9A-Fa-f:]+$'
		{
		  echo "PLAY_TRACK=$INPUT_TRACK"
		  echo "PLAY_RELEASE_STATUS=$INPUT_STATUS"
		  echo "PLAY_MODE=$INPUT_MODE"
		  echo "DERN_VERSION_CODE_FLOOR=$DERN_VERSION_CODE_FLOOR"
		  echo "ANDROID_UPLOAD_CERT_SHA256=$ANDROID_UPLOAD_CERT_SHA256"
		} >> "$GITHUB_ENV"
		"""
}

// A publish needs the device half of the conformance suite (the Keystore,
// the sheets' window flags, accessibility-sensitive windows and the 16 KB
// boot) green on the very commit it ships: a successful androidDevices run
// whose head is this run's commit. Dispatch androidDevices on the release
// ref first when the nightly has not run on it. validate-only commits
// nothing to a track, so it runs without one. Reads the Actions API with
// the job's token (actions: read), before any secret is fetched.
let _deviceEvidenceStep = {
	name: "Require the device tests for a publish"
	env: {
		INPUT_MODE:   "${{ inputs.mode || 'validate-only' }}"
		GITHUB_TOKEN: "${{ github.token }}"
	}
	run: """
		set -euo pipefail
		if [[ "$INPUT_MODE" != "publish" ]]; then
		  echo "mode $INPUT_MODE publishes nothing: the device tests are not required"
		  exit 0
		fi
		runs="$(curl -fsS \\
		  -H "Authorization: Bearer $GITHUB_TOKEN" \\
		  -H "Accept: application/vnd.github+json" \\
		  "$GITHUB_API_URL/repos/$GITHUB_REPOSITORY/actions/workflows/dern-androiddevices.yml/runs?head_sha=$GITHUB_SHA&status=success&per_page=1")"
		if [[ "$(jq -r '.total_count // 0' <<<"$runs")" -lt 1 ]]; then
		  echo "::error::No successful dern-androidDevices run on $GITHUB_SHA. Dispatch it on this ref and publish once it passes." >&2
		  exit 1
		fi
		echo "Device tests passed on $GITHUB_SHA: $(jq -r '.workflow_runs[0].html_url' <<<"$runs")"
		"""
}

// Every action in the playRelease job runs beside the upload signing key and
// the Play publisher credentials, so each is pinned to a full commit SHA rather
// than a mutable tag or branch, and the pipeline sets requirePinnedActions so
// `cuenv sync ci` refuses an unpinned one. Bump the SHA and the version comment
// together.
//
// The release job sets up no toolchain of its own: Rust with the Android
// targets, cargo-ndk, JDK 17, the Android SDK and NDK, and bundletool come
// from the flake's dev shell, which cuenv enters for the task. It restores no
// cache (no Rust, Gradle or Flutter cache): the Actions cache is shared with
// every other workflow on main, so a cache entry one of them wrote could feed
// compiled code into the signed bundle. The release builds from source.

// The committed apps/android/gradle/wrapper/gradle-wrapper.jar runs as code in
// every job that calls ./gradlew, so each such job first checks every wrapper
// jar in the checkout against Gradle's published checksums and fails on an
// unknown one. Pinned to a full commit SHA; bump it and the comment together.
let _gradleWrapperValidationStep = {
	name: "Validate Gradle wrapper"
	uses: "gradle/actions/wrapper-validation@8da46b539cd8fe6ab27ca75128919a18d757604c" // v6.4.1
	}

// Pull request jobs run code anyone with write access can change, so they get
// the same read-only token as the repository's pullRequest pipelines.
let _readOnly = {
	provider: github: permissions: {
		contents: "read"
		packages: "none"
		actions:  "none"
		issues:   "none"
	}
}

let _onPullRequestAndMain = {
	when: {
		pullRequest: true
		branch: ["main"]
		defaultBranch: true
		manual:        true
	}
}

ci: pipelines: {
	// The checks every change runs: formatting, lints, tests, the dependency
	// audits, the Quint models, the Nix package build, the committed iOS
	// bindings and the Tauri desktop backend, which sits outside the workspace.
	pullRequest: {
		when: pullRequest: true
		tasks: [_t.fmt, _t.clippy, _t.test, _t.deny, _t.desktopTauriDeny, _t.quint, _t.build, _t.iosBindings, _t.desktopTauri, _t.desktopTauriShell, _t.desktopGpui, _t.desktopGpuiDeny]
	}
	default: {
		when: {
			branch: ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.fmt, _t.clippy, _t.test, _t.deny, _t.desktopTauriDeny, _t.quint, _t.build, _t.iosBindings, _t.desktopTauri, _t.desktopTauriShell, _t.desktopGpui, _t.desktopGpuiDeny]
	}

	// Slower layers get their own jobs so they run alongside the checks.
	devnet: _readOnly & _onPullRequestAndMain & {
		tasks: [_t.devnet]
	}
	fuzz: _readOnly & _onPullRequestAndMain & {
		tasks: [_t.fuzz]
	}
	// Expanded so the job runs the android task's own steps (the Gradle wrapper
	// validation) before the task; a thin job runs only `cuenv ci`.
	android: _readOnly & _onPullRequestAndMain & {
		mode: "expanded"
		tasks: [_t.android]
	}

	// Publishes the native Android app to Google Play, by hand: validate-only
	// by default, or publish to the chosen track. The pipeline sets no cuenv
	// environment: the repository's `production` environment holds 1Password
	// references and Cloudflare variables for other projects, and the release
	// job beside the signing key must hold none of them. The task's secrets
	// name their Infisical environment themselves, and the job keeps the
	// GitHub `production` environment (ci.github.environment on the task).
	playRelease: {
		mode: "expanded"
		provider: github: {
			requirePinnedActions: true
			pins: "actions/checkout": {
				ref: "3d3c42e5aac5ba805825da76410c181273ba90b1"
				tag: "v7.0.1"
			}
		}
		concurrency: {
			group:            "dern-play-release"
			cancelInProgress: false
	}
		// Manual only until the cutover (A26): every run builds the native
		// app, so main no longer publishes on push. The workflow file and the
		// pipeline name are unchanged, so GITHUB_RUN_NUMBER, and with it the
		// versionCode, keeps counting from the Flutter releases.
		when: manual: {
			mode: {
				description: "validate-only uploads into a Play edit, validates it and deletes it; publish commits the release"
				default:     "validate-only"
				type:        "choice"
				options:     ["validate-only", "publish"]
			}
			track: {
				description: "Google Play track (cutover: the owner's closed testing track for the upgrade test)"
				default:     "beta"
				type:        "choice"
				options:     ["internal", "alpha", "beta", "production", "cutover"]
			}
			status: {
				description: "Release status (auto falls back to draft on draft Play apps)"
				default:     "auto"
				type:        "choice"
				options:     ["auto", "completed", "draft"]
			}
		}
		tasks: [_t.playRelease]
	}

	// A new RustSec advisory against either lock file fails without a code
	// change.
	advisories: {
		when: {
			scheduled: "41 6 * * *"
			manual:    true
		}
		tasks: [_t.deny, _t.desktopTauriDeny, _t.desktopGpuiDeny]
	}

	// The device half of the Android conformance suite (Android design A24):
	// the Keystore, the sheets' window flags, accessibility-sensitive windows
	// and the 16 KB page-size boot, on Gradle managed devices. Nightly, since
	// two emulators take longer than a pull request should wait, and by hand
	// on a release ref: playRelease publishes only a commit this pipeline
	// passed on.
	androidDevices: _readOnly & {
		mode: "expanded"
		when: {
			scheduled: "17 5 * * *"
			manual:    true
		}
		tasks: [_t.androidDevices]
	}
}

tasks: [string]: hermetic: false

tasks: {
	fmt: schema.#Task & {
		description: "Check formatting"
		command:     "cargo"
		args: ["fmt", "--all", "--check"]
		inputs: _rust
	}

	clippy: schema.#Task & {
		description: "Lint every crate and target, denying warnings"
		command:     "cargo"
		args: ["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]
		inputs: _rust
	}

	test: schema.#Task & {
		description: "Run unit, scenario, property and known-answer tests"
		command:     "cargo"
		args: ["test", "--workspace"]
		inputs: _rust
	}

	deny: schema.#Task & {
		description: "Audit dependencies for advisories, sources and licences"
		command:     "cargo"
		args: ["deny", "check", "advisories", "sources", "licenses"]
		inputs: list.Concat([_rust, ["deny.toml"]])
	}

	// apps/desktop/src-tauri is its own Cargo workspace with its own lock file.
	// --all-features audits the Tauri shell's dependencies as well as the
	// backend's.
	desktopTauriDeny: schema.#Task & {
		description: "Audit the Tauri desktop app's dependencies for advisories, sources and licences"
		command:     "cargo"
		args: ["deny", "--manifest-path", "apps/desktop/src-tauri/Cargo.toml", "--all-features", "--locked", "--config", "deny.toml", "check", "advisories", "sources", "licenses"]
		inputs: list.Concat([_rust, ["deny.toml", "apps/desktop/src-tauri/Cargo.toml", "apps/desktop/src-tauri/Cargo.lock"]])
	}

	// The iOS app compiles the committed Swift bindings in ios/Generated.
	// Regenerate them from dern-mobile and fail when they differ, so a change
	// to an export cannot leave the iOS app behind. Kotlin bindings are
	// generated at build time and checked by the Android build. The Swift
	// sources are also checked for client-side cryptography.
	iosBindings: schema.#Task & {
		description: "Check that ios/Generated matches the dern-mobile exports and the Swift implements no cryptography"
		command:     "bash"
		args: ["-euo", "pipefail", "-c", """
			node --test --test-name-pattern='ios|obvious' scripts/client-crypto.test.mjs
			scripts/ios.sh --bindings-only
			if ! git diff --exit-code -- ios/Generated || [ -n "$(git ls-files --others --exclude-standard -- ios/Generated)" ]; then
			  echo "ios/Generated is out of date: run scripts/ios.sh --bindings-only and commit the result." >&2
			  exit 1
			fi
			"""]
		inputs: list.Concat([_rust, ["ios/**", "scripts/ios.sh", "scripts/client-crypto.test.mjs"]])
	}

	// The Tauri backend links the workspace crates but is not a workspace
	// member, so `cargo test --workspace` does not build it. Without the
	// tauri-desktop feature it needs no WebKitGTK.
	desktopTauri: schema.#Task & {
		description: "Lint and test the Tauri desktop backend without the WebView shell"
		command:     "bash"
		args: ["-euo", "pipefail", "-c", "cargo clippy --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings && cargo test --locked --manifest-path apps/desktop/src-tauri/Cargo.toml"]
		inputs: list.Concat([_rust, ["apps/desktop/src-tauri/**"]])
	}

	// The same checks with the tauri-desktop feature, which compiles the
	// window, the event wiring and the quit hook. It needs WebKitGTK, so it
	// runs in the flake's tauri shell (Linux only).
	desktopTauriShell: schema.#Task & {
		description: "Lint and test the Tauri desktop shell with WebKitGTK"
		command:     "nix"
		args: ["develop", "--accept-flake-config", ".#tauri", "-c", "bash", "-euo", "pipefail", "-c", "cargo clippy --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets --features tauri-desktop -- -D warnings && cargo test --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --features tauri-desktop"]
		inputs: list.Concat([_rust, ["apps/desktop/src-tauri/**"]])
	}

	// apps/desktop-gpui is its own Cargo workspace with its own lock file and
	// deny.toml, which adds [bans] for gpui's hot-reload and screen-capture
	// crates.
	desktopGpuiDeny: schema.#Task & {
		description: "Audit the GPUI desktop app's dependencies for advisories, bans, sources and licences"
		command:     "cargo"
		args: ["deny", "--manifest-path", "apps/desktop-gpui/Cargo.toml", "--locked", "check", "advisories", "bans", "sources", "licenses"]
		inputs: ["apps/desktop-gpui/Cargo.toml", "apps/desktop-gpui/Cargo.lock", "apps/desktop-gpui/deny.toml"]
	}

	// Check the GPUI sources for client-side cryptography, lint the GPUI
	// workspace in the dev shell, which carries its Wayland, X11 and Vulkan
	// libraries, then build and test the dern-gpui package. The root
	// workspace jobs never see these libraries.
	desktopGpui: schema.#Task & {
		description: "Lint, build and test the GPUI desktop app"
		command:     "bash"
		args: ["-euo", "pipefail", "-c", "node --test --test-name-pattern='gpui|obvious' scripts/client-crypto.test.mjs && nix develop --accept-flake-config -c cargo clippy --locked --manifest-path apps/desktop-gpui/Cargo.toml --all-targets -- -D warnings && nix build --no-link -L .#dern-gpui"]
		inputs: ["apps/desktop-gpui/**", "flake.nix", "flake.lock", "scripts/client-crypto.test.mjs"]
	}

	quint: schema.#Task & {
		description: "Model-check the Quint specs"
		command:     "sh"
		args: ["-c", "npm install --prefix \"$TMPDIR/quint\" --no-audit --no-fund @informalsystems/quint@0.35.0 >/dev/null && PATH=\"$TMPDIR/quint/node_modules/.bin:$PATH\" scripts/quint.sh 10000"]
		inputs: ["specs/**", "scripts/quint.sh", "env.cue"]
	}

	// Builds the dern binary as a Nix package in the sandbox.
	build: schema.#Task & {
		description: "Build the dern package with Nix"
		command:     "nix"
		args: ["build", "--no-link", "-L", ".#dern"]
		inputs: _rust
	}

	devnet: schema.#Task & {
		description: "Run the devnet integration tests, the CLI walkthrough and the OAuth check"
		command:     "bash"
		args: ["scripts/devnet.sh"]
		inputs: list.Concat([_rust, ["devnet/devnet.mjs", "devnet/package.json", "scripts/devnet.sh", "scripts/devnet-credential.mjs", "scripts/e2e.sh", "scripts/oauth-e2e.mjs"]])
	}

	fuzz: schema.#Task & {
		description: "Run every fuzz target for two minutes"
		command:     "bash"
		args: ["scripts/fuzz.sh", "120"]
		inputs: list.Concat([_rust, ["fuzz/**", "scripts/fuzz.sh"]])
	}

	// The Android modules, with dern-mobile bound for arm64-v8a: the signing
	// pin, the single-copy check, no secret read outside Rust's release in the
	// autofill and credential classes, no client-side cryptography, the JVM and
	// Robolectric tests (including the custom Lint checks' own tests and the
	// security conformance suite, whose map the conformance script checks) and
	// lint with those checks. The release bundle check and the Play uploader are
	// tested here too, so a change that breaks either fails before a release.
	android: schema.#Task & {
		description: "Check the Android signing pin, single copy, secret release and client-side cryptography, then test and lint the Android modules"
		command:     "bash"
		args: ["-euo", "pipefail", "-c", "node scripts/android-signer.test.mjs && node --test scripts/android-single-copy.test.mjs && node --test scripts/android-secret-release.test.mjs && node --test scripts/android-conformance.test.mjs && node --test --test-name-pattern='android|obvious' scripts/client-crypto.test.mjs && node --test scripts/android-verify-bundle.test.mjs && node --test scripts/publish-play.test.mjs && scripts/android.sh --abis arm64-v8a && cd apps/android && ./gradlew --no-daemon testDebugUnitTest :core:security:test :lint-rules:test lintDebug"]
		inputs: list.Concat([_rust, _androidInputs])
		ci: github: steps: before: [_gradleWrapperValidationStep]
	}

	// The managed devices boot from the emulator and system images of the
	// android-emulator dev shell (x86_64), so dern-mobile is bound for x86_64.
	// Each device runs by itself with the page size it must boot with, which
	// DeviceSecurityTest requires, so the 16 KB device cannot pass as 4 KB.
	androidDevices: schema.#Task & {
		description: "Run the Android device conformance tests on Gradle managed devices with 4 KB and 16 KB pages"
		command:     "bash"
		args: ["-euo", "pipefail", "-c", "nix develop --accept-flake-config .#android-emulator -c bash -euo pipefail -c 'scripts/android.sh --abis x86_64 && cd apps/android && ./gradlew --no-daemon -Pandroid.testoptions.manageddevices.emulator.gpu=swiftshader_indirect -Pandroid.testInstrumentationRunnerArguments.expectedPageSize=4096 pixelApi35DebugAndroidTest && ./gradlew --no-daemon -Pandroid.testoptions.manageddevices.emulator.gpu=swiftshader_indirect -Pandroid.testInstrumentationRunnerArguments.expectedPageSize=16384 pixelApi35SixteenKilobytePagesDebugAndroidTest'"]
		inputs: list.Concat([_rust, _androidInputs, ["flake.nix", "flake.lock"]])
		ci: github: steps: before: [_gradleWrapperValidationStep]
	}

	// Builds the native app's release bundle with Gradle from freshly built
	// dern-mobile, checks it offline (scripts/android-verify-bundle.sh, with
	// its fixture tests first), then validates it in a Play edit or publishes
	// it (PLAY_MODE).
	playRelease: schema.#Task & {
		description: "Build an upload-signed AAB of the native Android app with Gradle, verify it, and validate or publish it on Google Play"
		command:     "bash"
		args:        ["-euo", "pipefail", "-c", "node --test scripts/publish-play.test.mjs && node --test scripts/android-verify-bundle.test.mjs && bash scripts/publish-play.sh"]
		inputs:      _playInputs
		labels:      ["infisical"]
		env: {
			ANDROID_UPLOAD_KEYSTORE_BASE64:   _dernSecret & {secretName: "ANDROID_UPLOAD_KEYSTORE_BASE64"}
			ANDROID_UPLOAD_KEYSTORE_PASSWORD: _dernSecret & {secretName: "ANDROID_UPLOAD_KEYSTORE_PASSWORD"}
			ANDROID_UPLOAD_KEY_ALIAS:         _dernSecret & {secretName: "ANDROID_UPLOAD_KEY_ALIAS"}
			ANDROID_UPLOAD_KEY_PASSWORD:      _dernSecret & {secretName: "ANDROID_UPLOAD_KEY_PASSWORD"}
			GOOGLE_PLAY_SERVICE_ACCOUNT_JSON: _dernSecret & {secretName: "GOOGLE_PLAY_SERVICE_ACCOUNT_JSON"}
		}
		ci: github: {
			environment: "production"
			// The device evidence step lists the androidDevices runs; nothing
			// else in the job reads the Actions API.
			permissions: actions: "read"
			steps: {
				before: [
					_deviceEvidenceStep,
					_gradleWrapperValidationStep,
					_playInputsStep,
				]
				after: [{
					name: "Upload signed Android App Bundle"
					if:   "always()"
					uses: "actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02" // v4.6.2
					with: {
						name:                "dern-play-release-aab"
						path:                "projects/dern/apps/android/app/build/outputs/bundle/release/app-release.aab"
						"if-no-files-found": "warn"
					}
				}]
			}
		}
	}
}
