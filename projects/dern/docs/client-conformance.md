# Client conformance

Every native Dern client (Android, iOS and the GPUI Linux desktop) must keep
every protection below. This file is the contract: each protection has an ID,
the layer that enforces it, the shared tests that prove the shared part, and
one evidence column per client.

Flutter is being replaced by native clients. Until a client's column is
complete, that client cannot be released (see [Rules](#rules)).

## Contents

1. [Rules](#rules)
2. [Shared defaults](#shared-defaults)
3. [Open items](#open-items)
4. [Protection catalogue](#protection-catalogue)
5. [Evidence per client](#evidence-per-client)
6. [Feature parity](#feature-parity)
7. [Flutter tests and their replacements](#flutter-tests-and-their-replacements)
8. [Manual checklists](#manual-checklists)

## Rules

- **Every row has an enforcing layer and a test.** Each S-ID names the layer
  that enforces it and at least one automated test, existing or to be written
  in a named work package (WP). A row relies on a manual check only when no
  automated test is possible (for example a real device's Keystore or screen
  capture), and then it names the [manual checklist](#manual-checklists).
- **Evidence is specific.** An evidence cell holds a test name and the CI job
  that runs it, or a manual checklist item with the device, OS version and
  build it was run on. "Done" without one of these does not count.
- **Platform designs map every row.** The Android, iOS and GPUI designs link
  this file and say, for every row, how that client implements it. A
  platform PR that implements a row fills its cell in the same PR.
- **No silent weakening.** Removing a row, or weakening what a row requires,
  needs a change to [`security-design.md`](security-design.md) in the same PR
  that says why.
- **Release gate.** A client's first release (the first Play production
  release, the first external TestFlight build, the first Linux package)
  links its column here with no row left Open. "N/A" needs a reason.
- **Policy lives in Rust.** Shared security policy goes in
  `crates/dern-session`, enforced by the facades (`dern-mobile` for Android
  and iOS, the desktop core for GPUI). A client never keeps its own copy of a
  rule that `dern-session` holds; it displays the values Rust returns.

## Shared defaults

These are the owner's decisions. Each is one constant in `dern-session`, and
every client shows the value Rust returns.

| Setting | Value | Where |
| --- | --- | --- |
| Idle auto-lock | 300 s by default, adjustable within 30-3600 s | `dern_session::policy::{DEFAULT_IDLE_TTL_SECS, MIN_IDLE_TTL_SECS, MAX_IDLE_TTL_SECS}` |
| Background | Lock as soon as the app is backgrounded (grace 0). "Keep unlocked briefly in background", up to the idle timeout, is an explicit opt-in | `DEFAULT_BACKGROUND_GRACE_SECS`, `SessionPolicy::keeping_unlocked_in_background` |
| Sensitive clipboard expiry | 30 s on every platform; not a setting | `dern_session::clipboard::SENSITIVE_CLIPBOARD_TTL_SECS` |
| Lock on screen-off, OS lock, protected data unavailable, system sleep | Always on; not a setting | `SessionState::{os_locked, system_sleep}` (no policy field) |
| Wrong-secret backoff | 5 free attempts, then 30 s doubling to 1 h | `dern_session::attempts` |
| Re-auth ticket lifetime | 60 s on the boot clock, single use, void after a lock | `dern_session::reauth::TICKET_TTL_SECS` |
| HIBP breach check | Off by default | client default (WP for each client's Watchtower) |
| Website icons | Off by default (opt-in); the old Flutter pref is not migrated | WP-C5 |

## Open items

Work-package acceptance criteria that are not met yet, and the decisions
they wait on. An item leaves this list only with the evidence that closes it.

| Item | State | What closes it |
| --- | --- | --- |
| WP-C7, `ssh-mldsa44-ed25519` SSH keys: "fixtures from Dart round-trip" | **Partly met.** Rust generates the kind (`generate_ssh_key`), and the public key lines Flutter wrote parse and keep their fingerprints. The Dart generator never made a keypair: its private keys do not parse (`crates/dern-core/tests/flutter_fixtures.rs`, `dart_ssh_mldsa44_ed25519_private_keys_were_never_keypairs`), so every such key a Flutter user generated is unusable, and the public half they may have installed on servers matches no private key. `dern item generate` and the desktop generator still refuse the kind. | **Owner decision, then a user-facing plan.** Proposed: keep the kind; add a Rust check that flags a stored `ssh-mldsa44-ed25519` item whose private key does not parse, shown in Watchtower and the item view as "This key was never usable: generate a new one and replace the public key on your servers", with a one-tap regenerate that keeps the item; then turn on generation in the CLI and desktop. The alternative is to drop the kind and flag the same items for deletion. Record the decision in the owner decisions and update this row. |

## Protection catalogue

"Enforced by" names the layer that enforces the protection once the
groundwork has landed. "Client hook" is what each client still does itself.
"Shared tests" are Rust tests that prove the shared part; a WP name means the
test is written in that work package. Test paths are relative to
`projects/dern`.

| ID | Protection | Enforced by | Client hook | Shared tests |
| --- | --- | --- | --- | --- |
| S1 | Idle auto-lock (see [defaults](#shared-defaults)), measured from the earlier of the last activity and the moment the app was backgrounded, on the boot clock, never extended by backgrounding, sleep or a wall-clock change. Deadlines live in memory only; a new process starts locked. | `dern-session` `SessionState`, applied by `dern-mobile` / the desktop core (timer and a lazy check on every call) | Report activity from the main app only (rate-limited); schedule a wake at `next_wake_boot_secs` (Android `AlarmManager.ELAPSED_REALTIME_WAKEUP`) | `crates/dern-session/src/policy.rs` (`idle_expiry_locks_and_activity_extends`, `a_wall_clock_change_never_moves_the_deadline`, `sleep_counts_towards_the_deadline`, `no_boot_clock_or_a_clock_going_backwards_fails_closed`); `crates/dern-session/tests/properties.rs` (`deadlines_stay_within_the_policy`, `a_wall_clock_change_never_changes_a_decision`); fuzz target `session`; `crates/dern-mobile/tests/session.rs` (`idle_expiry_locks_on_the_next_call_even_with_the_idle_task_asleep`, `the_idle_task_locks_with_no_call_arriving`, `the_idle_task_parks_between_events`, `a_new_client_on_the_same_home_starts_locked`, `the_legacy_client_has_no_idle_task`); `crates/dern-desktop-core/tests/desktop_backend.rs` (`idle_lock_fires_with_no_command_arriving`, `the_idle_timeout_is_the_shared_default_and_clamped`) |
| S2 | Lock on background after the grace (0 by default). Lock at once on screen-off, OS lock, protected data going away and system sleep, whatever the settings. Lock on quit. | `dern-session` decides; the facade locks | Android `ACTION_SCREEN_OFF` (`RECEIVER_NOT_EXPORTED`); iOS `protectedDataWillBecomeUnavailable`, `didEnterBackground`; Linux logind `Lock` / `PrepareForSleep`, ScreenSaver `ActiveChanged`, GPUI `on_system_sleep`, `on_app_quit` | `policy.rs` (`backgrounding_locks_at_once_by_default`, `os_lock_sleep_and_quit_always_lock`, `coming_back_after_a_background_lock_is_in_the_foreground`); `properties.rs` (`os_lock_and_sleep_lock_under_every_policy`); `crates/dern-mobile/tests/session.rs` (`os_lock_and_sleep_lock_under_every_policy`, `backgrounding_locks_at_once_by_default`); `crates/dern-desktop-core/tests/desktop_backend.rs` (`an_os_lock_or_sleep_from_the_watcher_locks`, `quit_wipes_the_clipboard`) |
| S3 | Unlocking from an autofill sheet, a credential sheet, process-text or the iOS extension never extends the main app's deadline; activity there never counts. A session a sheet unlocked lasts at most the idle timeout from that unlock (so a fill can finish even with grace 0), and the main app takes it over on coming to the foreground only within the background grace counted from that unlock: under the default grace of 0 the main app always locks and needs its own unlock, as on iOS, where the extension is a separate process. | `dern-session` `UnlockOrigin::Extension` | Pass the origin on every unlock; never report activity from a sheet; report `app_foregrounded` / `app_backgrounded` for the main app only (Android: `MainActivity`), never for a sheet | `policy.rs` (`an_extension_unlock_never_extends_the_app_deadline`, `an_extension_session_never_reaches_the_main_app_by_default`, `the_background_opt_in_lets_the_app_take_over_a_recent_extension_session`, `an_extension_session_ignores_activity_until_the_app_is_foregrounded`); `properties.rs` (`deadlines_stay_within_the_policy`: a sheet's session is bounded by the idle timeout from its unlock and locks on foreground past the grace); `crates/dern-mobile/tests/session.rs` (`an_extension_unlock_never_extends_the_app_deadline`, `an_extension_process_only_ever_unlocks_as_an_extension`) |
| S4 | Lock beats unlock: a lock bumps the generation, and an in-flight unlock, set-up, reauthorize, switch or sponsor step cannot publish afterwards. | `dern-session` `Generation`; already in `dern-mobile`; new for desktop unlock (WP-C6) | none | `crates/dern-session/src/generation.rs`; `crates/dern-mobile/src/lib.rs` (`pending_oauth_guard_only_clears_matching_generation`, `offline_unlock_succeeds_without_network_and_failed_activate_does_not_leak_protection`); `crates/dern-desktop-core/tests/desktop_backend.rs` (`a_lock_during_unlock_wins`, `a_sleep_during_unlock_wins`) |
| S5 | No secret result after a lock: `item`, history, diffs, attachment downloads, generator history, exports, CXF and Shamir combine return the locked error (`Failed("Dern is locked")` until WP-C13). | `dern-session` `Generation::guarded` in both facades | Drop results that carry a stale generation, including results from a system picker | `generation.rs` (`a_result_started_before_a_lock_is_refused`, `guarded_refuses_work_a_lock_overtook`); `properties.rs` (`the_generation_refuses_any_result_started_before_a_lock`); `crates/dern-mobile/tests/session.rs` (`secrets_started_before_a_lock_are_refused`, including `shamir_split` and `shamir_combine`, and `shamir_shares_split_and_combine_only_while_unlocked`, on both constructors); `crates/dern-desktop-core/tests/desktop_backend.rs` (`a_reveal_started_before_a_lock_returns_locked`) |
| S6 | Wrong-secret backoff, persisted and on the boot clock. On desktop every protector is counted, and a count is kept in memory so deleting the file does not reset it within a process. | `dern-session::attempts`, used by `dern-mobile` and (WP-C6) the desktop core | none | `crates/dern-session/src/attempts.rs` (`moving_the_wall_clock_forward_does_not_end_the_wait`, `the_in_memory_floor_survives_deleting_the_store`); `properties.rs` (`the_attempt_floor_survives_deleting_the_store`); `crates/dern-mobile/src/lib.rs` (`wrong_passphrases_make_later_unlocks_wait`, `wrong_passphrases_at_set_up_count_like_unlocks`); `crates/dern-desktop-core/tests/desktop_backend.rs` (`a_sixth_wrong_passphrase_waits`, `a_sixth_wrong_secret_service_key_waits`, `the_wait_survives_a_new_backend`); `crates/dern-desktop-core/src/attempts.rs` |
| S7 | Lock fan-out: every lock cancels pending OAuth (on a `with_session` client; the legacy `DernClient::new` client keeps a sign-in across a lock, because Flutter locks on every screen-off, also during set-up), set-up and sponsor approvals and wipes the clipboard record; clients wipe UI, autofill indexes, pending saves and revealed values, dismiss every pushed screen and sheet, stop the OAuth keep-alive. | Facade `lock()` + `LockListener` (`dern-mobile`; desktop in WP-C6) | `on_locked` on the main thread: reset navigation, clear view models, `LoginIndex.clear()`, `PendingSaveRegistry` wipe, iOS `dismissActiveSession`, close GPUI modals | `crates/dern-mobile/src/lib.rs` (`cancel_pending_oauth_unblocks_loopback_wait_immediately`, `only_a_session_client_cancels_a_pending_sign_in_on_lock`, `legacy_set_up_pairs_unless_a_lock_comes_while_the_code_is_shown`, `a_session_purge_and_reset_tells_the_listener_purge_once`); `crates/dern-mobile/tests/session.rs` (`the_listener_fires_once_per_lock_for_every_reason_and_may_call_back`, `each_real_trigger_tells_the_listener_once`, `a_blocked_approval_is_refused_by_a_lock`, on both constructors); `crates/dern-desktop-core/tests/desktop_backend.rs` (`a_pending_sign_in_is_cancelled_by_a_lock`, `a_pairing_in_progress_is_cancelled_by_a_lock`); the clipboard wipe in `crates/dern-mobile/src/clipboard.rs` (`the_wipe_runs_on_every_lock`) |
| S8 | Sensitive clipboard: OS sensitive or concealed flag, local only, 30 s wipe guarded by an ownership check, wipe on lock and after process death. Tickets, generator output, TOTP codes, Shamir shares and secret fields are secrets; URLs and the trust anchor are not. | `dern-session::clipboard` policy and record; facade sink (WP-C3a); desktop `ConcealedClipboard` (WP-C3b/c) | A clipboard sink: Android `EXTRA_IS_SENSITIVE` + clip timestamp; iOS `localOnly` + `expirationDate`; Linux concealed backend | `crates/dern-session/src/clipboard.rs` (all tests); `properties.rs` (`the_clipboard_wipe_spares_a_replaced_clip_and_clears_an_unknown_one`); Kotlin `ClipboardWipeTest`; `crates/dern-desktop-core/src/clipboard.rs` (all tests); `crates/dern-mobile/src/clipboard.rs` (mock-sink tests, including `clipboard_wipe_test_cases`, `the_wipe_runs_on_every_lock`, `a_restarted_client_clears_an_expired_clip`, `copy_item_field_decides_sensitivity_in_rust`, `a_lock_during_copy_item_field_keeps_the_value_off_the_clipboard`, `a_failing_sink_does_not_stop_a_lock_and_the_wipe_retries` and `a_field_is_secret_when_the_vault_types_cannot_be_read`); WP-C3b offer-list tests |
| S9 | Secrets are never copyable through text selection, drag, share or the primary selection; the only copy path is the sensitive clipboard. | Client | No selectable secret text, no copy/cut/drag, no primary selection | Client tests only (see [evidence](#evidence-per-client)) |
| S10 | Fresh re-authentication before plaintext, CXF or backup export, a protection change, a PDS purge, add-device, granting owner, `confirm_account`, loosening the session policy, deleting a passkey and (desktop) revoking a device. | `dern-session::reauth` scopes and single-use tickets, verified in the facades (WP-C4) | A biometric, Secure Enclave or FIDO2 UV prompt every time, never a cached key; the proof signs `Challenge::signed_message`, `"dern-reauth-v1" \|\| nonce \|\| len(scope) \|\| scope \|\| did` with a one-byte scope length (not the unprefixed form in the first design draft) | `crates/dern-session/src/reauth.rs` (all tests); `properties.rs` (`a_ticket_is_redeemed_at_most_once_and_only_as_issued`); `crates/dern-import/src/backup.rs` (`reauth_confirmation_bridges_to_export_authorization`); `crates/dern-mobile/src/import_export.rs` (`import_preview_apply_backup_and_reauth_plaintext_work`); `crates/dern-session/src/presence.rs` (all tests); `crates/dern-mobile/tests/reauth.rs` (fake presence signer: `a_presence_signed_ticket_exports_once`, `a_ticket_is_refused_for_another_scope_after_sixty_seconds_and_after_a_lock`, `a_cached_device_key_with_no_new_signature_cannot_produce_a_ticket`, `add_device_owner_grant_and_confirm_account_without_a_ticket_fail`, `a_passphrase_proof_is_counted_by_the_limiter`, `a_keyring_sealed_before_presence_enrolment_opens_and_enrols_on_unlock`, `a_ticket_is_refused_after_a_switch_to_another_account`; each `_with_reauth` call runs on the engine of the account its ticket was redeemed for); `crates/dern-desktop-core/tests/desktop_backend.rs` (`a_backup_export_without_reauthentication_fails`, `revoke_device_needs_a_fresh_hardware_key_assertion_every_time`) |
| S11 | Explicit risk acknowledgement before plaintext or CXF export; CSV is spreadsheet-safe unless `exact_csv`. | Rust; the `_with_reauth` exports take it only from an `Export` ticket whose challenge recorded it (`begin_reauth(Export, acknowledged_risk)`) | Show the warning before asking for the challenge | `crates/dern-import/src/backup.rs` (`spreadsheet_safe_csv_export_neutralises_every_column`, `exact_csv_export_keeps_values_and_warns_about_formula_cells`); `crates/dern-session/src/reauth.rs` (`an_acknowledgement_belongs_to_the_challenge_and_its_ticket`); `crates/dern-mobile/tests/reauth.rs` (`the_risk_acknowledgement_is_bound_to_the_export_ticket`) |
| S12 | Typed-DID confirmation for a PDS purge; a passkey (PRF) assertion before any recovery-set change, device revocation or replace-all; recovery origin and RP ID are compiled constants. | Rust (already) | Ship the constants; require UV and PRF | `crates/dern-mobile/src/lib.rs` (`enrolled_purge_pds_and_reset_wipes_pds_local_state_and_allows_reinit`, `fresh_device_oauth_sign_in_purge_previews_verifies_did_and_leaves_device_clean`) |
| S13 | Autofill: strict origin matching (scheme, port, PSL, no `www.` stripping), trusted browsers by package and certificate, unpinned app bindings never matched, overrides confirmed, no secrets in datasets or `PendingIntent` extras. Secret release is bound to the matched target. | `dern-session::autofill` (`login_matches`, `release_allowed`, `card_release_allowed`, `identity_release_allowed`) and `dern-session::browsers` (the versioned trusted-browser table); `dern-mobile` `autofill_fill`, `autofill_fill_field`, `autofill_copy_field` (the same release rule, copied through the clipboard sink), `pin_app_binding` and `totp_code`, which decide from the caller's package and certificate digests whether it is a trusted browser and record every release that relied on a confirmation (`autofill_overrides`) | View-structure parsing, caller certificates, the confirmation UI; call `autofill_fill` / `autofill_fill_field` instead of reading the item | `crates/dern-mobile/src/autofill.rs` (all tests); `crates/dern-session/src/autofill.rs` (`release_follows_the_match_rules`, `an_unpinned_app_binding_is_never_released_without_confirmation`, `a_card_needs_a_target_and_a_confirmation_for_an_http_page`); `crates/dern-session/src/browsers.rs` (`the_table_matches_the_kotlin_list_it_replaces`, `an_autofill_browser_needs_its_package_and_one_accepted_certificate`); `crates/dern-mobile/tests/autofill.rs` (`a_login_is_released_only_to_a_page_it_fits`, `a_browser_with_the_wrong_certificate_is_only_an_app`, `an_override_releases_and_is_recorded`, `an_unpinned_app_login_needs_a_confirmation_then_a_pin`, `cards_and_identities_need_a_target_and_cards_an_https_page`, `hand_picked_fields_are_masked_and_secrets_bound_to_the_target`, `a_hand_picked_copy_is_bound_to_the_target_and_copied_by_rust`, `a_fill_started_before_a_lock_is_refused`); `crates/dern-mobile/tests/session.rs` (`override_records_stay_with_their_account_and_go_on_every_lock`: the override records are read only for their own account and dropped by every lock and local wipe); Kotlin `StructureTest`, `LoginFieldsTest` |
| S14 | Passkey provider: the caller's origin comes from caller verification; UV comes from a proof, not a bool. | Rust `CallerInfo` (origin from asset links, the privileged-browser table, the Apple platform or the app itself; never from the client) and a presence proof (WP-C4) in one call: `create_passkey_for_caller_with_presence` (proof over `passkey_registration_verification_message(challenge)`, `"dern-passkey-uv-create-v1" \|\| SHA-256(challenge)`) and `assert_passkey_for_caller_with_presence` (proof over `passkey_user_verification_message(client_data_hash)`, `"dern-passkey-uv-v1" \|\| client_data_hash`). The `_for_caller` calls without a proof take `user_verified` from the client only while the keyring holds no presence key (the Flutter app never enrols one); once one is enrolled they refuse a `true`, so a key that cannot sign never turns into the app's word | Collect caller certificates; read the stated origin with `privileged_browser_allowlist_json`; CryptoObject / Secure Enclave UV signing exactly the prefixed message | `crates/dern-mobile/src/passkeys.rs` (`asset_links_verification_enforces_relation_package_and_cert_rotation`, `the_privileged_allowlist_json_carries_the_rust_table`, `in_app_and_apple_callers_get_the_relying_party_origin`); `crates/dern-session/src/browsers.rs` (`a_privileged_browser_states_an_https_origin_of_the_relying_party`, `an_untrusted_caller_that_states_an_origin_is_refused`); `crates/dern-mobile/tests/autofill.rs` (`an_untrusted_browser_cannot_state_a_passkey_origin`); `crates/dern-mobile/tests/reauth.rs` (`a_caller_bound_registration_takes_user_verification_from_a_proof`, `a_caller_bound_assertion_takes_user_verification_from_a_proof`, `passkey_user_verification_comes_from_a_presence_signature`, `an_enrolled_presence_key_refuses_user_verification_on_the_apps_word`); `crates/dern-session/src/presence.rs` (`the_registration_message_binds_the_challenge_and_no_other_proof`) |
| S15 | IME learning off on every secret, token and re-auth field and on free text that commonly holds secrets; no autocorrect, suggestions or spell check; iOS blocks third-party keyboards. | Client only | Android `IME_FLAG_NO_PERSONALIZED_LEARNING`; iOS `SecureField` + keyboard veto; GPUI `accepts_text_input = false` on secret fields | Client tests only |
| S16 | Secret-field classification defaults to secret; derived and open-type values are secret. | `dern-session::fields::is_secret_field`, exported by `dern-mobile` as `is_secret_field(kind, key)` and `DernClient::secret_fields(vault, kind)` | Ask Rust; never guess from key names | `crates/dern-session/src/fields.rs` (`a_card_number_is_secret`, `unknown_keys_default_to_secret`, `a_derived_field_is_secret_even_when_its_spec_says_not`, `every_open_value_is_secret`); `crates/dern-mobile/src/items.rs` (`secret_fields_follow_the_shared_classification`) |
| S17 | Website icons: off until opted in, from URL bindings only, never the item's own host, never private, loopback, `.local` or IP hosts, one icon service, memory-only cache dropped on lock. | `dern-session::icons` host, redirect and body rules (`IconFetch`); `dern-mobile` `website_icons_enabled` / `set_website_icons_enabled` (sealed in the keyring, off by default) and `website_icon` over the hardened client, cached in memory and emptied by every lock | Display bytes only; never load a remote image URL | `crates/dern-session/src/icons.rs` (all tests); fuzz target `session`; `crates/dern-store/src/keyring.rs` (`the_website_icon_opt_in_is_sealed_and_off_by_default`); `crates/dern-mobile/tests/autofill.rs` (`website_icons_are_off_by_default_and_fetch_only_from_the_service`, `icon_redirects_and_bodies_are_checked`) |
| S18 | Screen capture and app switcher: Android `FLAG_SECURE` on every window, recents screenshots off, privacy shield; iOS capture shield on every scene; GPUI shield on focus loss. The Android screenshot opt-in applies to `MainActivity` only and resets on every lock. | Client; Rust exposes `screen_capture_allowed` in `session_state()` | Window flags and overlays | `crates/dern-mobile/tests/session.rs` (`every_lock_resets_the_screenshot_opt_in`); client tests and the manual checklists |
| S19 | Device-key properties: StrongBox or Secure Enclave, biometric-only keys refused without class-3 biometrics, invalidation on new enrolment, keychain user presence on macOS; no Secret Service or DPAPI key treated as user-present. | Platform; the desktop core refuses a presence-less source for re-auth (WP-C4/C6) | Keystore / Secure Enclave / protector flags | `crates/dern-mobile/src/lib.rs` (`wrong_attempts_never_hold_back_a_device_key`); WP-C4 desktop Secret Service test; manual checklists |
| S20 | Plaintext, CXF and backup exports and attachment downloads go to a file, never on screen. Desktop: the backend picks the path (0700 directory, 0600 file, `create_new`, safe name). Mobile: the user picks the destination before the export runs; no decrypted copy is left in a cache. | Desktop core (WP-C6); client + `dern-session::files` name rule (mobile) | SAF / `UIDocumentPicker` | `crates/dern-session/src/files.rs` (ported desktop cases); `crates/dern-desktop-core/src/backend.rs` (`write_new_private_file_never_leaves_its_directory_or_replaces`, the `attachment_file_name` cases) |
| S21 | Android window hardening: `setHideOverlayWindows(true)`, `filterTouchesWhenObscured`, Dern's window excluded from autofill. | Client only | Re-apply in the Compose `MainActivity`; keep `hardenSheetWindow()` | Client tests only |
| S22 | Storage and backup hardening: Android no backup, cleartext off, temporary and cache paths pinned to app-private storage; iOS App Group `CompleteUnlessOpen`, excluded from backup, `ThisDeviceOnly` keys; desktop `$DERN_HOME` 0700. | Client (mobile); desktop core (desktop) | Manifest and entitlements | Client tests; WP-C6 |
| S23 | Android component and IPC hardening: only the intended components exported, `ProcessTextActivity` guarded, `PendingIntent`s immutable and secret-free, single-use pending-save tokens, unused permissions dropped, no stub source set in release. | Client only | Manifest, Gradle | Client tests only |
| S24 | Sign-in and external URLs: https-only sign-in, Custom Tabs / `ASWebAuthenticationSession` / system opener, manual callback checked against the loopback port and `state`, no secret in the keep-alive notification; desktop `validate_launch_url`. | Rust (callback validation); client (scheme check) | Scheme check before opening | `crates/dern-atproto/src/oauth.rs` (`validate_manual_callback_url_validates_scheme_host_port_path_and_state`); `crates/dern-mobile/src/lib.rs` (`submit_oauth_callback_invalid_keeps_loopback_alive_and_valid_completes`) |
| S25 | Passkey private keys are never revealed, copied or exported except through re-authenticated CXF. | Rust (already); `dern-session::fields::is_unrevealable` | none | `crates/dern-mobile/src/items.rs` (`passkey_private_keys_never_reach_the_app`, `saving_an_edited_passkey_keeps_its_stored_private_key`); `crates/dern-session/src/fields.rs` (`a_passkey_private_key_is_never_revealable`); `crates/dern-desktop-core/tests/desktop_backend.rs` (`a_derived_field_never_reveals_a_passkey_private_key`) |
| S26 | Recovery-credential origin pin matches the assetlinks fingerprint; strict PRF and `rawId` checks; iOS AASA served before passkeys work. | CI + client | Keep the check on the new path | `scripts/android-signer.test.mjs`; Kotlin `RecoveryResponseTest` |
| S27 | Secrets never reach logs, crash reports, notifications, window titles or the accessibility tree. | Client; Rust `Debug` impls redact | Password semantics and roles; a lint or test per platform | `crates/dern-store/src/keyring.rs` (`session_debug_hides_secrets`); `crates/dern-core/src/totp.rs` (`seven_digits_and_custom_period_work_and_debug_redacts_code`); client tests |
| S28 | Pairing: the SAS comparison cannot be approved by dismissing it (cancel rejects), an approval after a lock is refused, the ticket is a secret (S8). | Rust (generation checks, already) | A non-cancellable "Codes match" / "Reject" dialog | `crates/dern-core/src/pairing.rs` (`pairing_messages_hide_device_name_and_authenticate_reject`); `crates/dern-pairing/src/ticket.rs` (`rejects_missing_unbounded_expired_and_tampered_tickets`); `crates/dern-mobile/src/lib.rs` (`offline_unlock_succeeds_without_network_and_failed_activate_does_not_leak_protection`) |

## Evidence per client

Each cell says where the evidence comes from. "Open" means the client has
not shown it yet; the cell names the test or checklist that will, and the
platform WP that writes it. Replace "Open" with "Done" and the CI job, or the
device and build for a manual check, in the PR that delivers it.

- Android: `:app` `SecurityConformanceTest` (one test per row, Android
  design A24) and the Robolectric and Compose suites of the Android design
  §12; manual items in [Android device](#android-device). The Android design
  maps every row in §12.4.
- iOS: L1 XCTests and `DernUITests` (iOS design E1, §7); manual items in
  [iOS device](#ios-device). The iOS design maps every row in §6.1.
- GPUI: headless GPUI tests of the GPUI design §12 and its 8x view WPs;
  manual items in [Linux desktop](#linux-desktop). The GPUI design maps every
  row in §12.5.

| ID | Android | iOS | GPUI (Linux) |
| --- | --- | --- | --- |
| S1 | Open: session adoption done in `android` (A09: `NativeDernApplication` makes the client with `with_session`; `RealCoreSessionTest.afterTheDeadlineTheNextRepositoryCallIsLockedWithoutAnyAlarm`, `theDefaultIsFiveMinutesIdleAndNoBackgroundGrace`, `mainAppActivityExtendsTheDeadline`; `SessionLockPathTest.theWakeUpAlarmFollowsRustsNextWake`, `theAutoLockAlarmAsksRustForTheSessionState`; loosening needs re-authentication: `SessionPolicySettingsTest`, `RealCoreSessionTest.raisingTheTimeoutWithoutReauthenticationIsRefusedByRust`); `SecurityConformanceTest` idle lock with the AlarmManager wake (A24) | Open: L1 idle lock with the test timeout, moved onto `session_state()` after WP-C2 | Open: headless idle lock with no command arriving (WP-C6 timer) |
| S2 | Open: lifecycle and screen-off reporting done in `android` (A09: `SessionLockPathTest.screenOffTellsRustTheOsLocked`, `theMainActivityReportsForegroundAndBackgroundAndSheetsDoNot`, `aConfigurationChangeIsNotATripToTheBackground`, and a picker, sign-in tab or passkey ceremony the app opens is not one either, still bounded by the idle deadline and screen-off: `aForeignActivityTheAppStartedIsNotATripToTheBackground`, `anExpectationCoversOneStopOnly`, `anExpectationLapsesAfterItsWindow`, `screenOffStillLocksWhileAForeignActivityCoversTheApp`; `RealCoreSessionTest.theBackgroundLockIsNeverLaterThanFiveMinutesEvenWithAHalfHourIdleTimeout`, `aBackgroundTripDoesNotExtendTheDeadline`); device check A1 | Open: L1 background lock; device check I1 | Open: mock logind and ScreenSaver watcher test; desktop check L1 |
| S3 | Open: sheet unlock passes `Extension` done in `android` (A09: `unlockFromSheet`; `RealCoreSessionTest.aSheetUnlockArmsTheBackgroundDeadlineAndSheetActivityNeverExtendsIt`, which also shows the main app locks on coming to the foreground under the default policy); a Compose check that `MainActivity` shows the lock screen after a sheet unlock (A24) | Open: extension unlock passes `Extension`; locks on `viewDidDisappear` | N/A: no extension windows (the browser extension goes through `dern-nmh`) |
| S4 | Open: Robolectric lock during unlock | Open: L1 lock during unlock | Open: lock during unlock wins (WP-C6) |
| S5 | Open: epoch guard drops secret results after a lock (`:core:data`). A lock request (explicit or screen-off) is queued behind the lifecycle events before it and returns before Rust locks; in that window Rust's generation guard is the only guard, and the epoch moves when the listener runs. `DernRepository.lock` waits for both (`PendingApprovalsTest.theRepositorysLockReturnsOnlyOnceRustsListenerRefusedTheApproval`) | Open: L1 stale result dropped | Open: `reveal_field` started before a lock returns `Locked` (WP-C6) |
| S6 | Open: backoff display test | Open: backoff display test | Open: sixth wrong secret waits, passphrase and mock Secret Service (WP-C6) |
| S7 | Open: the single lock path done in `android` (A09: every lock reaches Kotlin through Rust's `LockListener`, epoch first, then the `LockHooks` stages; `SessionLockPathTest.theListenerBumpsTheEpochBeforeEveryHookAndBeforeTheLoginIndexIsCleared`, `aThrowingHookDoesNotStopTheLock`, `lockNowOnlyAsksRustToLock`; `LockHooksTest`; `RealCoreSessionTest.aLockResolvesAPendingApprovalAsRefusedAndEndsTheSignIn`); `lockDismissesEveryOpenScreen` (A24) | Open: `DernUITests` sheets dismissed on lock | Open: modals closed and revealed values zeroised on lock |
| S8 | Open: the sink done in `android` (A10: `DernClipboard` is a session client's registered `ClipboardSink`, its timer and alarm ask Rust to expire the clip, and `SensitiveClipboard` is the only copy API, its countdown Rust's TTL; `RealCoreClipboardTest`: `aSensitiveCopyReachesTheSinkMarkedSensitiveAndTheCountdownIsRustsTtl`, `aClipReplacedByTheUserIsNotWiped`, `aLockWipesTheSecretClip`, `aPublicCopyIsNotSensitiveAndStartsNoCountdown`; `ClipboardSinkModeTest`; `SensitiveClipboardTest.aCopyThatFinishesAfterALockIsWipedAgain`; `SessionLockPathTest.theClipboardAlarmHasRustExpireTheClip`; `ClipboardBannerTest`; `ClipboardWipeTest`); `pairingTicketCopyIsSensitive` (A11); the autofill sheet copies a one-time code it has no field for through `copy_secret`, and process-text's read-only copy goes through `autofill_copy_field`, so the native app never calls `DernClipboard.copy` and no sheet picks a TTL (`SheetReleaseTest.aOneTimeCodeWithNoFieldToFillIsCopiedThroughRust`, `aReadOnlyCopyGoesThroughRustAndOnlyAConfirmedSecretIsCopied`); the Flutter app's legacy client, which has no sink, keeps `DernClipboard.copy` until it is deleted | Open: L1 `localOnly` + expiry through the injected pasteboard | Open: WP-C3b offer list; desktop check L2 (Klipper, GNOME) |
| S9 | Open: lint guard against `SelectionContainer`; no selectable secret node | Open: `DernUITests` no system Copy on secrets | Open: headless test, no primary-selection write for secret fields |
| S10 | Open: Rust side done (`crates/dern-mobile/tests/reauth.rs`, fake presence signer); A31 adoption done in `android`: every gated call takes a Rust ticket made from a presence-key signature or a Rust-checked passphrase, with a fake presence signer holding a real P-256 key against a fake ticket book that verifies as Rust does (`ProtectionProviderTest`: `aGatedCallWithACachedKeyAndNoNewSignatureFails`, `aReplayedSignatureCannotMakeATicket`, `aSignatureFromAKeyThatWasNotEnrolledCannotMakeATicket`, `theOperationGetsATicketForItsScopeSignedOverRustsExactMessage`, `twoGatedCallsInARowSignTwiceAndNeverUnwrapTheDeviceKey`, `thePromptNamesWhatItAuthorises`, `aKeyringWithoutAPresenceKeyEnrolsOneWithTheDeviceKeyFirst`, `anInvalidatedPresenceKeyIsEnrolledAgainOnceThenSignsANewChallenge`, `aDeviceKeyUnlockEnrolsThePresenceKeyWithTheSamePrompt`, `aWrongPassphraseIsCountedByRustAndStopsTheOperation`; `RepositoryReauthenticationTest`: `everyGatedMethodPassesItsTicketToTheTicketTakingCall`, `noGatedOperationTakesAProtection`; `RealCoreRepositoryTest`: `rustRefusesEveryGatedOperationWithoutAnUnlockedKeyring`, `rustRefusesATicketItNeverIssued`; `PresenceKeyModeTest`); then device check A3 for each key mode (per-use biometric or device credential on API 30+, per-use biometric-only on API 28–29, 15 s time-bound with the prompt immediately before the signature) | Open: Rust side done (same tests); adoption, then device check I3 | Open: backup export and root operations done (`a_backup_export_without_reauthentication_fails`, `revoke_device_needs_a_fresh_hardware_key_assertion_every_time`); tickets for the other scopes come with the GPUI adoption |
| S11 | Open: dialog done in `android` (`ReauthenticationDialogsTest.acknowledgedRiskIsFalseUnlessTheBoxWasTicked`); the acknowledgement goes into the `Export` challenge (`ProtectionProviderTest`: `anExportThatNeedsTheRiskAcknowledgementIsRefusedWithoutItBeforeAnyPrompt`, `theAcknowledgementIsRecordedInTheChallengeOnlyForTheExportsThatTakeIt`); the export screens use it in A19 and A20 | Open: warning sheet test | Open: warning dialog test |
| S12 | Open: typed-DID dialog test | Open: typed-DID sheet test | Open: typed-DID dialog test |
| S13 | Open: `StructureTest`, `LoginFieldsTest`; done in `android` (A30): the autofill, process-text, save and password sheets release secrets only through `autofill_fill`, `autofill_fill_field`, `autofill_fields`, `totp_code`, `pin_app_binding` and `autofill_update_login`, passing the caller's package, certificates and reported page so Rust refuses a non-matching target or an untrusted browser's page without a recorded `OverrideConfirmation` (`crates/dern-mobile/tests/autofill.rs`); the sheets pass no confirmation until the user gives one and show Rust's refusal, and nothing released before a lock is filled after it (`SheetReleaseTest`: `anUntrustedBrowsersPageIsPassedAsReportedWithNoConfirmationAndRustsRefusalIsShown`, `anAppTheItemDoesNotFitIsRefusedWithoutAConfirmation`, `aProcessTextReturnPassesNoConfirmationAndShowsRustsRefusal`, `aLockWhileTheCodeIsConfirmedFillsNothing`; the credential sheets rest on the Rust tests and `PasskeyCallerTest`); the android task fails on a direct `item(` or `totpNow(` call, a call that returns a whole item or an export, or any client call not on its reviewed list under `autofill/` or `credential/` (`scripts/android-secret-release.test.mjs`); then device checks A4 and A5 | Open: `ASCredentialServiceIdentifier` passed as target (WP-C5) | N/A: no OS autofill service on Linux |
| S14 | Open: done in `android` (A30): the credential sheets pass `CallerInfo` (`PasskeyCallerTest`) to `create_passkey_for_caller_with_presence` / `assert_passkey_for_caller_with_presence`, and Rust derives the origin, refusing a stated origin from an untrusted browser (`crates/dern-mobile/tests/reauth.rs`); UV is the presence key's signature over `passkey_registration_verification_message` / `passkey_user_verification_message`, with the client data hash Rust builds (`passkey_assertion_client_data`) when the request has none; a keyring without an enrolled presence key keeps the device-key prompt flag, and one with a key never falls back to it: a failed enrolment check is thrown, and a key that does not match or was invalidated fails the ceremony until the next unlock enrols a new one (Rust refuses the flag too); then device check A4 | Open: RP from the request as `CallerInfo` (WP-C5) | Open: a `uv_required` extension passkey approval is refused without a `UserVerification` ticket (GPUI design §8.4) |
| S15 | Open: `SecretTextField` `EditorInfo` flags in both states; sheet IME flags (WP-C14) | Open: keyboard veto and `SecureField` tests (WP-C14) | Open: headless `accepts_text_input` test; desktop check L3 (IBus, Fcitx5) |
| S16 | Open: `:core:security` field policy table calls Rust | Open: L1 table tests incl. `#CreditCard.number` (WP-C14) | Open: masked DTOs from the desktop core (`secret_field_rule_is_default_deny` in `crates/dern-desktop-core/tests/desktop_backend.rs`) |
| S17 | Open: plumbing done in `android` (A10: `WebsiteIcons` over Rust's opt-in, a 200-entry in-memory cache emptied on every lock, `ItemIcon` decodes bytes only; `RealCoreWebsiteIconsTest.iconsAreOffByDefaultAndNoIconIsAskedFor`, `aLegacyShowWebsiteIconsAloneLeavesRustOff`; the Flutter build's `showWebsiteIconsOptIn` is not moved into the keyring, so icons start off after the upgrade (`AppContainer` runs no unlocked upkeep; owner question 6 open); `WebsiteIconsTest.withIconsOffNoIconIsAskedFor`, `theCacheIsEmptyAfterALockAndTheOptInIsReadAgain`; `PreferencesStoreTest`; the `DernNetworkAccess` lint guard); the Appearance switch (A18) | Open: no remote image URL loaded | Open: no URL passed to `img()`, no HTTP client in the GPUI app |
| S18 | Open: Robolectric `FLAG_SECURE` on every `Dern*` window; device check A2 | Open: capture shield on every scene; device check I2 | Open: focus-loss shield test; desktop check L4 |
| S19 | Open: device check A3 (StrongBox, class-3 biometrics, enrolment invalidation) | Open: device check I3 | Open: desktop check; `a_secret_service_keyring_cannot_satisfy_export_without_the_passphrase` passes (WP-C4) |
| S20 | Open: SAF writes mode `"wt"`, document deleted on failure, nothing in cache | Open: `DernUITests` no temporary export file left | Open: backend-chosen path, 0600, `create_new` (WP-C6) |
| S21 | Open: Robolectric `MainActivity` window flags | N/A: Android only | N/A: Android only |
| S22 | Open: manifest check (`allowBackup=false`, extraction rules, cleartext off) | Open: App Group protection and backup exclusion test | Open: `$DERN_HOME` 0700 (WP-C6) |
| S23 | Open: manifest export check; release build refuses the stub source set | N/A: Android only | N/A: Android only |
| S24 | Open: https-only sign-in URL check | Open: https-only sign-in URL check (WP-C14) | Open: `validate_launch_url` test (WP-C6) |
| S25 | Open: no reveal or copy action for a passkey private key | Open: no reveal or copy action for a passkey private key | Open: no reveal or copy action for a passkey private key |
| S26 | Open: `RecoveryResponseTest`, `android-signer.test.mjs` on the new path (WP-C15) | Open: AASA served check before passkeys | N/A: no recovery credential provider on Linux |
| S27 | Open: password semantics test; lint on `Log.*` with non-constant arguments | Open: `SecureField` and accessibility test | Open: AccessKit `PasswordInput` with no value; desktop check L5 (Orca) |
| S28 | Open: dialogs done in `android` (A11: `PairingCodeDialog` and `PairingTicketDialog` are `DernAlertDialog`s that tapping outside and Back do not dismiss, so "Codes match" and "Reject" are the only answers; a lock or the 120 s timeout returns `false` to Rust and closes the dialog, and the ticket goes with the pairing; `PairingDialogsTest`: `backDoesNotDismissTheCodeDialog`, `aLockWhileTheCodeDialogIsOpenReturnsFalseToRustAndClosesIt`, `theTimeoutReturnsFalseToRustAndClosesTheDialog`, `theTicketDialogShowsTheQrCodeMasksTheTicketAndCopiesItAsASecret`; `OnboardingViewModelTest.aLockDuringPairingDropsTheTicketAndStartsOnboardingAgain`; the ticket is copied as a secret: `RepositoryOnboardingServiceTest.pairingTicketCopyIsSensitive`, `RealCorePairingTest.pairingTicketCopyIsSensitiveBeforeSetUp`); the SAS check in `SecurityConformanceTest` (A24) | Open: SAS sheet cannot be dismissed into approval | Open: SAS dialog cannot be dismissed into approval |

## Feature parity

The bar is Flutter Android as shipped, plus the native-only features each
client already has. iOS is measured against the same reference; GPUI is
measured against Tauri. "New" Rust APIs are groundwork work packages.

### Mobile (Flutter Android reference)

This table keeps every detail of the design's parity map (design-core §3.1):
a port is checked against each item named in the first column, not just the
feature's name. "Q3" refers to the open owner question in design-core §8.

| Feature (Flutter Android today) | Rust API | Android native | iOS native today | Notes |
| --- | --- | --- | --- | --- |
| Welcome: create a passkey account (backup passkey, passphrase or biometric keyring, "re-pair if biometrics change") | `setup_with_passkeys` | port | yes (iOS 18 for PRF) | |
| Pair a device (ticket, SAS) and recover | `pair`, `setup_with_passkeys(Recover)` | port; add the biometric option (Flutter gap §12.10) | yes | S28; ticket copy is S8 |
| Reset PDS data when signed out (purge with sign-in) | `preview_purge_pds_with_sign_in`, `purge_pds_with_sign_in` | port | yes | S12 |
| OAuth pending card: reopen, cancel, manual callback paste; keep-alive service | `submit_oauth_callback`, `cancel_pending_oauth` | port (reuse `OAuthKeepAliveService`) | yes | S24; consider Custom Tabs without `SHARE_STATE_ON` |
| Session expired, "Sign in again" | `reauthorize` | add (no Flutter UI) | yes | |
| Lock screen and unlock backoff display | `unlock`, new `unlock_from` | port | yes | S1-S6 |
| Local-first: `cached_vaults`, outbox writes, pending-writes badge, "Sync now", background flush loop, `onVaultSync` reload | `cached_vaults`, `queue_offline_write`, `flush_outbox`, `pending_writes` | port (reuse the `DernNativeRuntime` loop) | n/a (iOS loads eagerly) | Easy to lose: it is Dart and dispatcher logic today |
| Vaults: home, favourites, all items, filters, search, create vault (personal), join vault | `vaults`, `items*`, `search_items`, `create_vault`, `join_vault` | port; add confirmation and error handling for join | partial (no cross-vault home) | |
| Item detail: tiered fields, reveal, sensitive copy, live TOTP, version history, diff and restore, archive, trash, favourite, rotation callout | `item`, `item_history`, `item_version_diff`, `restore_item_version`, new `copy_item_field`, `totp_code` | port | yes (fix S9, S16) | No Dart TOTP; S5 |
| Attachments | `upload_attachment`, `download_attachment`, `delete_attachment` | port; upgrade to real files (Flutter is text-only, no download) | yes | S20 |
| Item editor: CUE types, generate in field, IME rules, URL bindings including `androidapp://`, custom sections, tags, notes, `#Env` editor, SSH keypair | `item_types`, `put_rich_item`, `generate_secret`, `generate_ssh_key` | port | partial | `ssh-ed25519` and `ssh-mldsa44-ed25519` keypairs from Rust (`generate_ssh_key`). Flutter's Dart ML-DSA generator wrote random bytes, not a keypair: its public key lines parse, its private keys do not (`crates/dern-core/tests/flutter_fixtures.rs`). Affected users need a plan; see [Open items](#open-items) |
| Contact card: link and sync from a system contact | `put_rich_item` | port (the contact picker intent needs no permission) | no | Preferences are not secret |
| Watchtower: HIBP toggle, include archived, severities, open item, dismiss | `run_watchtower`, `dismiss_watchtower_alert` | port | yes | HIBP off by default (owner decision) |
| Generator: kinds, regenerate and record, history (masked, sensitive copy, clear), save and reset defaults, strength checker | `generate_secret`, `generator_history`, `measure_secret_strength` | port (strength checker in Rust, IME-protected) | partial (no defaults, no checker) | S5, S15 |
| Settings: appearance, themes, Material You, website-icon opt-in | new `set_website_icons_enabled`, `website_icon` | port (Compose dynamic colour) | no | S17; icons off by default |
| Account and security: accounts, switch, trust anchor copy (not sensitive), idle timeout, clipboard expiry display and "wipe now", lock now, allow screenshots until lock, Danger Zone purge | `list_accounts`, `switch_account`, `trust_anchor`, new `session_state`, `set_session_policy` | port | yes (timeout), no (clipboard chip) | The idle timeout becomes persisted, sealed in the keyring |
| Change keyring protection | `change_protection`, `change_protection_with_reauth` | add (no Flutter UI) | yes | S10 |
| Android Autofill and Passkeys card: status, set provider, credential-provider settings, Chrome 135+ third-party autofill status and deep link | none (platform) | port (`ChromeAutofillHelper`) | yes (identity-store status) | |
| Autofill service, inline suggestions, save, manual pick, process-text, credential provider (Android 14+) | `logins`, `credit_cards`, `identities`, `totp_entries`, new `autofill_fill`, `pin_app_binding`, `CallerInfo` | reuse Kotlin (WP-C15), then switch to the Rust release (WP-C5) | yes (extension, QuickType) | S13, S14 |
| Passkeys screen: list, create in app, delete, CXF export, CXF import | `list_passkeys`, `create_passkey`, `delete_passkey`, `export_passkeys_cxf`, `import_passkeys_cxf` | port | partial (no list or delete) | Delete needs S10; CXF to a file only (S20) |
| Import and backup: 13 formats, picker (50 MB cap), paste, dry run, duplicate policy, `.dern-backup` create, inspect and restore, plaintext export | `preview_import`, `apply_import`, `export_dern_backup`, `inspect_dern_backup`, `restore_dern_backup`, `export_plaintext_reauth` | port; add backup save to a file | yes | S10, S11, S20 |
| Devices and sync: recovery passkeys (add, test, replace, remove, replace all), devices, revoke preview and revoke, add device (sponsor) with QR and SAS, outbox list, flush and discard, conflicts | `recovery_passkeys`, `manage_recovery_passkey`, `replace_passkeys`, `devices`, `preview_revoke_device`, `revoke_device_with_passkey`, `add_device`, outbox and conflict calls | port; QR via new `qr_matrix` | yes | `add_device` needs S10 |
| Members: sweep, rotate key, remove member | `members`, `sweep_vault`, `rotate_vault`, `unshare_vault` | port; add confirmations (Flutter has none) | yes | |
| Share a vault or item (role, expiry), check and confirm an account | `share_vault`, `share_item`, `check_account`, `confirm_account` | add (no Flutter UI; iOS has it) | yes | Owner grant and `confirm_account` need S10 |
| Shamir M-of-N split and combine, share QR | `shamir_split`, `shamir_combine`, `qr_matrix` | port | no | Combine reads shares split by Flutter's Dart code and by Rust (`crates/dern-core/tests/flutter_fixtures.rs`); S5, S8. No client implements the crypto: `scripts/client-crypto.test.mjs` runs in the android, iOS bindings and GPUI tasks |
| Travel Mode, audit log | not exported | not shipped | no | |
| Preview Sandbox, web companion | none | not shipped | n/a | Deleted |

### Desktop (Tauri reference, GPUI on Linux)

Every Tauri view needs a GPUI equivalent or an explicit owner decision to drop
it: unlock with every protector and the profile picker; sign-in (OAuth
loopback, manual callback, pair, recover, create with a hardware key); vaults
(smart filters, tags, search, inspector, reveal, copy, live TOTP, URL launch,
history and restore, conflicts, attachments with the downloads folder); the
item editor; Spotlight (Ctrl+K, Ctrl+Shift+Space, cross-account search and
quick copy); the generator with history; Watchtower; the CUE studio (pull,
redacted preview, push); devices and team (device tree, revoke with a hardware
key, sponsor and joiner pairing with QR and SAS, members, check and confirm an
account, share and unshare, sweep, rotate); import and backup; the
Authorization Host queue; the profile switcher; lock (Ctrl+L); idle and
clipboard countdowns.

Inherited gaps to fix or decide consciously: no HIBP checker in production; no
producer for the Authorization Host queue in the desktop process; the FIDO2
credential only from `DERN_FIDO2_CREDENTIAL_ID`; `resolve_account_keys`
ignoring `RootAuthInput`.

## Flutter tests and their replacements

These Dart tests are deleted with `apps/flutter`. Each protection they
covered moves to a Rust test, a Robolectric or Compose test, or an XCTest.

| Dart test | What it covered | Rust replacement | Android replacement | iOS replacement |
| --- | --- | --- | --- | --- |
| `auto_lock_test.dart` | Idle lock, background lock, the Dart timer | `dern-session` `policy.rs` and `properties.rs` (WP-C1, done); `crates/dern-mobile/tests/session.rs` (WP-C2, done) | `SecurityConformanceTest` idle and background lock with the AlarmManager wake (Android A24) | L1 idle lock with the test timeout on `session_state()` (iOS E1) |
| `session_gate_test.dart` | Locked, unlocked and set-up gating; lock wipes state | `crates/dern-mobile/src/lib.rs` (`a_new_install_is_not_set_up`, `an_abandoned_pairing_is_reset`); `crates/dern-mobile/tests/session.rs` (`the_listener_fires_once_per_lock_for_every_reason_and_may_call_back`) | Compose `lockDismissesEveryOpenScreen`, `ViewModelStore` cleared on lock (Android A24) | `DernUITests` lock covers every window, sheets dismissed (iOS E1) |
| `secret_text_input_test.dart` | No autocorrect, suggestions or IME learning on secret fields, also once revealed; `#Env` values obscured | `dern-session` `fields.rs` (`every_open_value_is_secret`, WP-C1, done) | Compose `SecretTextField` `EditorInfo` flags in both states (Android A24); sheet flags (WP-C14) | Keyboard veto and `SecureField` tests (WP-C14, iOS E1) |
| `ux_enhancements_test.dart` | `extractPrimaryDomain` icon host rule, favicon opt-in, generator defaults | `dern-session` `icons.rs` (`flutter_extract_primary_domain_cases`, WP-C1, done); WP-C5 opt-in tests | Icons off → no `website_icon` call; generator defaults test (Android A24) | No remote image URL loaded (iOS E1) |
| `widget_flows_test.dart` | End-to-end screen flows: unlock, item detail, copy, export warnings | Existing `dern-mobile` flow tests (`vouch_cascade_rich_items_and_outbox_work`, `import_preview_apply_backup_and_reauth_plaintext_work`) | Compose flow tests per screen (Android Phase 2 WPs) | `DernUITests` flows (iOS E1) |
| `method_channel_bridge_test.dart` | The Flutter method-channel dispatcher | Not needed: native clients call UniFFI directly; UniFFI surface tested by `dern-mobile` tests | `:core:data` Robolectric against the real core, error mapping (Android A24) | L1 tests against the generated bindings |

## Manual checklists

Use these only for rows no automated test can cover. Record the device, the
OS version, the build and the date in the evidence cell.

### Android device

- **A1** Screen off with Dern unlocked locks it; opening it again shows the
  lock screen.
- **A2** Screenshots and screen recording show a black window for Dern's
  activities, autofill and credential sheets and every dialog; recents show
  no content. The screenshot opt-in affects `MainActivity` only and is off
  after the next lock.
- **A3** For each key mode (per-use on API 30+, biometric-only per-use on API
  28-29, the 15 s time-bound key without class-3 biometrics): every
  re-authentication shows the prompt; a new biometric enrolment invalidates
  the key.
- **A4** Passkey creation from Chrome and from a non-allowlisted browser: the
  second is refused.

### iOS device

- **I1** Backgrounding and protected data going away lock Dern.
- **I2** Screen recording and AirPlay mirroring show the capture shield on
  every scene.
- **I3** Every re-authentication prompts the Secure Enclave key; a new Face
  ID enrolment invalidates a `.biometryCurrentSet` key.

### Linux desktop

- **L1** Locking the session (logind) and suspending lock Dern.
- **L2** On KDE Plasma, Klipper keeps no history of a Dern secret copy; GNOME
  is recorded with the known limit that history extensions may ignore the
  hint.
- **L3** Secret fields take dead keys and XKB compose but no IME prediction,
  under IBus and Fcitx5, on Wayland and X11; X11 shows the keystroke warning.
- **L4** Revealed values are hidden when the window loses focus.
- **L5** Orca reads secret fields as password fields with no value.
