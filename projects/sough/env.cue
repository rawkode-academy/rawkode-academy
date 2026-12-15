package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
)

schema.#Project

name:        "sough"
displayName: "Sough"
group:       "Applications"

// playRelease reads Android signing and Play Developer credentials from
// Infisical via GitHub OIDC (`labels: ["infisical"]`). Pull-request and non-deploy
// jobs never label tasks "infisical", so they never request an Infisical token.
_ciInfisicalOidc: true

_soughSecret: _infisicalSecret & {secretPath: "/projects/sough"}

let _t = tasks

let _rust = [
	"Cargo.toml",
	"Cargo.lock",
	"rustfmt.toml",
	"clippy.toml",
	"crates/**",
	"flake.nix",
	"flake.lock",
	"env.cue",
]

let _flutterInputs = [
	"apps/flutter/analysis_options.yaml",
	"apps/flutter/pubspec.yaml",
	"apps/flutter/pubspec.lock",
	"apps/flutter/lib/**",
	"apps/flutter/test/**",
	"apps/flutter/web/**",
	"scripts/flutter.sh",
	"env.cue",
]

let _androidInputs = list.Concat([
	_rust,
	[
		"apps/flutter/pubspec.yaml",
		"apps/flutter/pubspec.lock",
		"apps/flutter/lib/**",
		"apps/flutter/android/**",
		"scripts/flutter.sh",
	],
])

let _playInputs = list.Concat([
	_androidInputs,
	[
		"scripts/publish-play.mjs",
		"scripts/publish-play.test.mjs",
		"scripts/publish-play.sh",
	],
])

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

let _androidSdkSetupStep = {
	name: "Install Android SDK 36 & NDK 28"
	run:  """
		set -euo pipefail
		sdk_root="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}"
		sdkmanager_bin="$(ls -1 "$sdk_root"/cmdline-tools/*/bin/sdkmanager 2>/dev/null | sort -V | tail -n 1 || true)"
		if [ -z "$sdkmanager_bin" ]; then
		  echo "::error::sdkmanager not found under $sdk_root/cmdline-tools" >&2
		  exit 1
		fi
		{ yes || true; } | "$sdkmanager_bin" --sdk_root="$sdk_root" --licenses >/dev/null || true
		"$sdkmanager_bin" --sdk_root="$sdk_root" "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;28.2.13676358"
		{
		  echo "ANDROID_HOME=$sdk_root"
		  echo "ANDROID_SDK_ROOT=$sdk_root"
		  echo "ANDROID_NDK_HOME=$sdk_root/ndk/28.2.13676358"
		} >> "$GITHUB_ENV"
		{
		  echo "$(dirname "$sdkmanager_bin")"
		  echo "$sdk_root/platform-tools"
		} >> "$GITHUB_PATH"
		"""
}

// cuenv sets a task's env itself, so a GitHub expression there arrives
// unexpanded. Pass the manual inputs through the job environment instead
// (push runs have no inputs and get the defaults).
let _playInputsStep = {
	name: "Pass Play release inputs"
	env: {
		INPUT_TRACK:  "${{ inputs.track || 'internal' }}"
		INPUT_STATUS: "${{ inputs.status || 'auto' }}"
	}
	run: """
		{
		  echo "PLAY_TRACK=$INPUT_TRACK"
		  echo "PLAY_RELEASE_STATUS=$INPUT_STATUS"
		} >> "$GITHUB_ENV"
		"""
}

let _flutterSetupStep = {
	name: "Setup Flutter"
	uses: "subosito/flutter-action@v2"
	with: {
		"flutter-version": "3.50.0"
		channel:           "stable"
		cache:             true
	}
}

let _javaSetupStep = {
	name: "Setup Java 17"
	uses: "actions/setup-java@v5"
	with: {
		distribution:   "temurin"
		"java-version": "17"
	}
}

let _rustCacheStep = {
	name: "Cache Rust Android targets"
	uses: "Swatinem/rust-cache@v2"
	with: {
		workspaces: "projects/sough"
		key:        "flutter-android"
	}
}

let _cargoNdkStep = {
	name: "Install cargo-ndk"
	run:  "PATH=\"${CARGO_HOME:-$HOME/.cargo}/bin:$PATH\" cargo install cargo-ndk --locked --version 4.1.2"
}

ci: pipelines: {
	pullRequest: {
		when: pullRequest: true
		tasks: [_t.fmt, _t.clippy, _t.test, _t.deny]
	}
	default: {
		when: {
			branch: ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.fmt, _t.clippy, _t.test, _t.deny]
	}

	devnet: _readOnly & _onPullRequestAndMain & {
		tasks: [_t.devnet]
	}

	advisories: {
		when: {
			scheduled: "41 6 * * *"
			manual:    true
		}
		tasks: [_t.deny]
	}

	flutter: _readOnly & _onPullRequestAndMain & {
		mode:  "expanded"
		tasks: [_t.flutterWebAndTests, _t.androidApk]
	}

	compose: _readOnly & {
		when: pullRequest: true
		mode: "expanded"
		tasks: [_t.composeDebug]
	}

	playRelease: {
		mode:        "expanded"
		environment: "production"
		concurrency: {
			group:            "sough-play-release"
			cancelInProgress: false
		}
		when: {
			branch: ["main"]
			defaultBranch: true
			manual: {
				track: {
					description: "Google Play track"
					default:     "internal"
					type:        "choice"
					options: ["internal", "alpha", "beta", "production"]
				}
				status: {
					description: "Release status (auto falls back to draft on draft Play apps)"
					default:     "auto"
					type:        "choice"
					options: ["auto", "completed", "draft"]
				}
			}
		}
		tasks: [_t.playRelease]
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
		description: "Run unit, property and scenario tests"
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

	devnet: schema.#Task & {
		description: "Run the devnet integration tests against local PDS instances"
		command:     "bash"
		args: ["scripts/devnet.sh"]
		inputs: list.Concat([_rust, ["devnet/devnet.mjs", "devnet/package.json", "scripts/devnet.sh"]])
	}

	flutterWebAndTests: schema.#Task & {
		description: "Analyze Flutter codebase, run unit/widget tests, and build Web bundle"
		command:     "bash"
		args: ["scripts/flutter.sh", "all"]
		inputs: _flutterInputs
		ci: github: steps: {
			before: [_flutterSetupStep]
			after: [{
				name: "Upload Sough Web bundle"
				uses: "actions/upload-artifact@v4"
				with: {
					name:                "sough-flutter-web"
					path:                "projects/sough/apps/flutter/build/web"
					"if-no-files-found": "error"
				}
			}]
		}
	}

	composeDebug: schema.#Task & {
		description: "Test the native Android reader and build a debug APK"
		command: "bash"
		args: ["scripts/check-compose.sh"]
		inputs: list.Concat([_rust, [
			"apps/android/**",
			"apps/flutter/android/app/src/**",
			"scripts/android-engine.sh",
			"scripts/check-compose.sh",
		]])
		ci: github: steps: {
			before: [
				{
					name: "Setup Rust Android target"
					uses: "dtolnay/rust-toolchain@stable"
					with: targets: "aarch64-linux-android"
				},
				_cargoNdkStep,
				_javaSetupStep,
				_androidSdkSetupStep,
				{
					name: "Setup Gradle"
					uses: "gradle/actions/setup-gradle@v4"
					with: "gradle-version": "9.5.0"
				},
			]
			after: [{
				name: "Archive debug APK and test results"
				uses: "actions/upload-artifact@v4"
				with: {
					name: "sough-compose-debug"
					path: """
						projects/sough/apps/android/build/outputs/apk/debug/*.apk
						projects/sough/apps/android/build/test-results/testDebugUnitTest/*.xml
						projects/sough/apps/android/build/test-results/screens/*.png
						"""
					"if-no-files-found": "error"
				}
			}]
		}
	}

	androidApk: schema.#Task & {
		description: "Build arm64-v8a release APK with bundled sough-mobile UniFFI library"
		command:     "bash"
		args: ["scripts/flutter.sh", "apk", "--with-rust-android"]
		env: {
			SOUGH_BUILD_MODE:   "release"
			SOUGH_ANDROID_ABIS: "arm64-v8a"
		}
		inputs: _androidInputs
		ci: github: steps: {
			before: [
				{
					name: "Setup Rust Android target"
					uses: "dtolnay/rust-toolchain@stable"
					with: targets: "aarch64-linux-android"
				},
				_rustCacheStep,
				_cargoNdkStep,
				_javaSetupStep,
				_androidSdkSetupStep,
				_flutterSetupStep,
			]
			after: [{
				name: "Upload arm64-v8a release APK"
				uses: "actions/upload-artifact@v4"
				with: {
					name:                "sough-android-arm64-apk"
					path:                "projects/sough/apps/flutter/build/app/outputs/flutter-apk/app-release.apk"
					"if-no-files-found": "error"
				}
			}]
		}
	}

	playRelease: schema.#Task & {
		description: "Build Play-signed AAB with Rust UniFFI and publish to Google Play"
		command:     "bash"
		args: ["-euo", "pipefail", "-c", "node --test scripts/publish-play.test.mjs && bash scripts/publish-play.sh"]
		inputs: _playInputs
		labels: ["infisical"]
		env: {
			ANDROID_UPLOAD_KEYSTORE_BASE64:   _soughSecret & {secretName: "ANDROID_UPLOAD_KEYSTORE_BASE64"}
			ANDROID_UPLOAD_KEYSTORE_PASSWORD: _soughSecret & {secretName: "ANDROID_UPLOAD_KEYSTORE_PASSWORD"}
			ANDROID_UPLOAD_KEY_ALIAS:         _soughSecret & {secretName: "ANDROID_UPLOAD_KEY_ALIAS"}
			ANDROID_UPLOAD_KEY_PASSWORD:      _soughSecret & {secretName: "ANDROID_UPLOAD_KEY_PASSWORD"}
			GOOGLE_PLAY_SERVICE_ACCOUNT_JSON: _soughSecret & {secretName: "GOOGLE_PLAY_SERVICE_ACCOUNT_JSON"}
		}
		ci: github: {
			environment: "production"
			steps: {
				before: [
					{
						name: "Setup Rust Android targets"
						uses: "dtolnay/rust-toolchain@stable"
						with: targets: "aarch64-linux-android,armv7-linux-androideabi"
					},
					_rustCacheStep,
					_cargoNdkStep,
					_javaSetupStep,
					_androidSdkSetupStep,
					_flutterSetupStep,
					_playInputsStep,
				]
				after: [{
					name: "Upload signed Android App Bundle"
					if:   "always()"
					uses: "actions/upload-artifact@v4"
					with: {
						name:                "sough-play-release-aab"
						path:                "projects/sough/apps/flutter/build/app/outputs/bundle/release/app-release.aab"
						"if-no-files-found": "warn"
					}
				}]
			}
		}
	}
}
