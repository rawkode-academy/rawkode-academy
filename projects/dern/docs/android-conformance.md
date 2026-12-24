# Android conformance map

Every protection the native Android app must keep, mapped to the tests that
prove it or to a device check (Android design A24, §12.2). Three lists feed
it:

- the Android rows of [`client-conformance.md`](client-conformance.md), S1
  to S28;
- the Android column of the API inventory's conformance checklist, M1 to M15
  (`inventory-mobile-api.md` §8);
- the Flutter Android audit commits (`inventory-android.md` §7), which the
  native app must not lose.

`scripts/android-conformance.test.mjs` runs in the `android` task. It fails
when an ID or commit has no row here, a row names nothing, a named test does
not exist, a device check is not in the
[Android device checklist](client-conformance.md#android-device), or a test
of `SecurityConformanceTest` or `DeviceSecurityTest` is mapped by no row.

How a row is proved:

- `SecurityConformanceTest` (`:app`, Robolectric) runs the app as it ships:
  the manifest's application, the app's own `AppContainer`, the real
  `MainActivity` and the real core (the host build of dern-mobile through
  JNA, on an enrolled device that unlocks offline). Only the two Keystore
  keys are stand-ins. It runs on every change in the `android` task.
- `DeviceSecurityTest` (`:app` `androidTest`) runs what a JVM cannot show on
  the Gradle managed devices `pixelApi35` and
  `pixelApi35SixteenKilobytePages` (API 35, x86_64, 4 KB and 16 KB pages),
  booted from `nix develop .#android-emulator`, each run told the page size
  it must boot with. The `androidDevices` pipeline runs it nightly; device
  check **A7** runs it on real phones too.
- Device checks **A1** to **A8** are the manual items for what no test can
  drive (a real screen capture, the system's keyboards, other apps, real
  hardware, the shrunk release on an arm64 phone).
- A reference `crates/<path>::<name>` is a Rust test in dern-mobile or
  dern-core that proves the shared part; `Class.method` is a Kotlin test in
  `apps/android`.

## Client conformance rows

| ID | Protection | Proved by |
| --- | --- | --- |
| S1 | Idle auto-lock on the boot clock, with a wake at Rust's next deadline | `SecurityConformanceTest.idleLockFiresWithNoCallArrivingAndTheWakeAlarmFollowsRust`, `RealCoreSessionTest.afterTheDeadlineTheNextRepositoryCallIsLockedWithoutAnyAlarm`, `RealCoreSessionTest.aBackgroundTripDoesNotExtendTheDeadline`, `SessionLockPathTest.theWakeUpAlarmFollowsRustsNextWake`, `crates/dern-mobile/tests/session.rs::the_idle_task_locks_with_no_call_arriving` |
| S2 | Lock on background and screen-off | `SecurityConformanceTest.screenOffAndGoingToTheBackgroundLockAtOnce`, `SessionLockPathTest.screenOffTellsRustTheOsLocked`, `RealCoreSessionTest.keepingUnlockedInBackgroundIsRustsPolicyAndTurnsOnOnlyWithATicket`, `SystemAutofillSettingsIntentsTest.everySettingsPageIsAnnouncedAsAForeignActivityBeforeItOpens`, `DeviceSecurityTest.theAppStartsAndLoadsItsCoreOnFourAndSixteenKilobytePages`, device check **A1** |
| S3 | A sheet's unlock never opens the main app | `SecurityConformanceTest.aSheetUnlockNeverOpensTheMainApp`, `RealCoreSessionTest.aSheetUnlockArmsTheBackgroundDeadlineAndSheetActivityNeverExtendsIt` |
| S4 | A lock during an unlock wins | `SecurityConformanceTest.aLockDuringAnUnlockWins`, `ProtectionUnlockSourceTest.aLockWhileThePromptIsUpKeepsTheDeviceKeyFromRust`, `ProtectionUnlockSourceTest.aLockWhileRustUnlocksLocksRustAgain`, `RootViewModelTest.anUnlockedAnswerThatArrivesAfterALockIsDropped` |
| S5 | No secret result after a lock | `SecurityConformanceTest.noSecretIsShownOrReturnedAfterALock`, `RepositoryEpochGuardTest.aLockDuringTheCallDropsEverySecretResultAndOnlyThose`, `RealCoreRepositoryTest.rustDropsAnItemWhenALockRunsDuringTheCall` |
| S6 | Rust's wrong-secret backoff, shown as Rust words it | `SecurityConformanceTest.theWrongSecretBackoffIsRustsAndShownAsRustWordsIt`, `LockScreenTest.theBackoffMessageIsShownAsRustWordsIt` |
| S7 | The lock fan-out dismisses every screen and wipes caches | `SecurityConformanceTest.lockDismissesEveryOpenScreen`, `SessionLockPathTest.theListenerBumpsTheEpochBeforeEveryHookAndBeforeTheLoginIndexIsCleared`, `MainActivityTest.aLockWhileStoppedClearsTheSessionBeforeTheNextStart` |
| S8 | Sensitive clipboard, Rust's expiry, wiped by a lock | `SecurityConformanceTest.pairingTicketCopyIsSensitive`, `RealCoreClipboardTest.aSensitiveCopyReachesTheSinkMarkedSensitiveAndTheCountdownIsRustsTtl`, `RealCoreClipboardTest.aLockWipesTheSecretClip`, `ClipboardWipeTest.unreadableClipIsClearedAfterProcessRestart` |
| S9 | No copy through selection | `SecurityConformanceTest.noSecretCanBeSelectedOrCopiedBySelection`, `GeneratorScreenTest.theOutputIsPlainTextThatCannotBeSelectedOrCopiedBySelection`, `ItemDetailScreenTest.theSemanticsTreeHasNoSelectableTextAndNoSecretInClear`, `DernSecretEditTextTest.copyCutAndShareAreRefusedEvenWhenAKeyboardAsks` |
| S10 | A fresh re-authentication for every gated call, never the device key | `SecurityConformanceTest.everyGatedCallReauthenticatesFreshAndNeverWithTheDeviceKey`, `ProtectionProviderTest.twoGatedCallsInARowSignTwiceAndNeverUnwrapTheDeviceKey`, `ProtectionProviderTest.aGatedCallWithACachedKeyAndNoNewSignatureFails`, `RealCoreRepositoryTest.rustRefusesATicketItNeverIssued` |
| S11 | Risk acknowledgement before a plaintext export | `SecurityConformanceTest.aPlaintextExportNeedsTheRiskAcknowledgementInItsTicket`, `ReauthenticationDialogsTest.acknowledgedRiskIsFalseUnlessTheBoxWasTicked`, `PlaintextExportViewModelTest.nothingIsPickedOrExportedWithoutTheRiskAcknowledgement` |
| S12 | The typed DID before a purge | `SecurityConformanceTest.aPurgeIsRefusedUnlessTheTypedDidMatchesExactly`, `PdsPurgeViewModelTest.thePurgeIsDisabledUntilTheDidMatchesExactly` |
| S13 | Autofill releases through Rust only, to the system only | `SecurityConformanceTest.autofillIsBoundOnlyByTheSystemAndReleasesNothingWhileLocked`, `DeviceSecurityTest.theAutofillSheetIsSecureAndAccessibilitySensitive`, `crates/dern-mobile/tests/autofill.rs::a_login_is_released_only_to_a_page_it_fits`, `crates/dern-mobile/tests/autofill.rs::a_fill_started_before_a_lock_is_refused`, device checks **A4**, **A5** and **A6** |
| S14 | The passkey provider: system-bound, origin from Rust | `SecurityConformanceTest.theCredentialProviderIsBoundOnlyByTheSystemAndTakesItsBrowsersFromRust`, `PasskeyCallerTest.aCallerThatStatedAnOriginTheListRefusedIsRefusedNotTreatedAsAnApp`, `crates/dern-mobile/tests/autofill.rs::an_untrusted_browser_cannot_state_a_passkey_origin`, device check **A4** |
| S15 | No keyboard learning in secret fields, masked or shown | `SecurityConformanceTest.everySecretFieldTurnsKeyboardLearningOffInBothStates`, `DernSecretEditTextTest.revealedFieldsKeepTheFlagsAndShowTheText`, `SheetInputConfigurationTest.everySheetInputStateKeepsTheKeyboardFromLearning`, device check **A5** |
| S16 | Field secrecy from Rust, unknown fields secret | `SecurityConformanceTest.fieldSecrecyComesFromRustAndAnUnknownFieldIsSecret` |
| S17 | Website icons off by default, none fetched | `SecurityConformanceTest.websiteIconsAreOffByDefaultAndNoneIsFetched`, `RealCoreWebsiteIconsTest.iconsAreOffByDefaultAndNoIconIsAskedFor`, `crates/dern-mobile/tests/autofill.rs::website_icons_are_off_by_default_and_fetch_only_from_the_service` |
| S18 | FLAG_SECURE, and the screenshot opt-in ends at the next lock | `SecurityConformanceTest.theWindowIsSecureAndTheScreenshotOptInEndsAtTheNextLock`, `ScreenCaptureWiringTest.sheetsResumedWhileScreenshotsAreAllowedKeepFlagSecure`, `ProtectedWindowsTest.everyWrapperWindowIsSecureAndFiltersObscuredTouches`, `DeviceSecurityTest.theMainWindowIsSecureAndAccessibilitySensitive`, device check **A2** |
| S19 | The device key: unwrapped behind a prompt each time, zeroed, Keystore-bound | `SecurityConformanceTest.theDeviceKeyIsUnwrappedForEachUnlockAndZeroedAfterUse`, `DeviceSecurityTest.theKeystoreSealsTheDeviceKeyBehindTheScreenLock`, `ProtectionProviderTest.aStagedKeyIsCommittedOnlyOnSuccessAndZeroedAfter`, device check **A3** |
| S20 | Exports only to a picked document, nothing in the cache | `SecurityConformanceTest.exportsGoOnlyToAPickedDocumentAndNothingIsLeftInTheCache`, `DocumentExportsTest.aFailedWriteDeletesTheCreatedDocument`, `BackupViewModelTest.aBackupIsWrittenToThePickedFileAndNotKeptAfterwards` |
| S21 | Window hardening | `SecurityConformanceTest.theMainWindowHidesOverlaysDropsObscuredTouchesAndStaysOutOfAutofill`, `MainActivityTest.theWindowIsHardened`, `UnlockSheetTest.theSheetWindowAndRootAreHardened` |
| S22 | No backup, no cleartext, private temporary paths | `SecurityConformanceTest.nothingIsBackedUpNothingIsCleartextAndTemporaryPathsArePrivate`, `DeviceSecurityTest.temporaryPathsArePinnedInsideAppStorage` |
| S23 | Only the intended components exported, the real core bound | `SecurityConformanceTest.onlyTheIntendedComponentsAreExportedAndUnusedPermissionsAreGone`, `NativeDernApplicationTest.theManifestNamesTheNativeApplication` |
| S24 | https-only sign-in pages | `SecurityConformanceTest.signInOpensOnlyHttpsPages`, `CustomTabsSignInLauncherTest.everyPageThatIsNotHttpsWithAHostIsRefused` |
| S25 | A passkey private key is never shown or copied | `SecurityConformanceTest.aPasskeyPrivateKeyIsAlwaysSecret`, `PasskeysScreenTest.anExportedCxfNeverEntersTheSemanticsTreeOrAnyView`, `PasskeyTransfersTest.whatArrivesGoesToRustAndIsWipedHere`, `SystemPasskeyTransferSourceTest.theDocumentComesBackAndItsFileIsGone`, `crates/dern-mobile/tests/autofill.rs::hand_picked_fields_are_masked_and_secrets_bound_to_the_target` |
| S26 | Recovery pinned to the Play signer | `SecurityConformanceTest.theAppDeclaresTheRecoveryDomainsAssetLinks`, `RecoveryResponseTest.publishedPlaySignerIsRequiredInVerifiedLineage` |
| S27 | Secrets read as passwords, only accessibility tools read the window | `SecurityConformanceTest.aPassphraseReadsAsAPasswordAndOnlyAccessibilityToolsReadTheWindow`, `MainActivityTest.onlyAccessibilityToolsMayReadTheWindow`, `DeviceSecurityTest.theMainWindowIsSecureAndAccessibilitySensitive` |
| S28 | The pairing code comparison: a lock refuses, dismissing never approves | `SecurityConformanceTest.theCodeComparisonIsRefusedByALock`, `PairingDialogsTest.backDoesNotDismissTheCodeDialog`, `PendingApprovalsTest.aLockRefusesAndALaterApprovalChangesNothing` |

## Mobile API checklist (Android column)

| ID | Requirement | Proved by |
| --- | --- | --- |
| M1 | Idle lock 300 s by default, 30-3600 s, on the boot clock, kept across background trips | `SecurityConformanceTest.idleLockFiresWithNoCallArrivingAndTheWakeAlarmFollowsRust`, `RealCoreSessionTest.theDefaultIsFiveMinutesIdleAndNoBackgroundGrace`, `RealCoreSessionTest.aBackgroundTripDoesNotExtendTheDeadline`, `SessionPolicySettingsTest.keepingUnlockedInBackgroundIsOffByDefault` |
| M2 | Lock on screen-off | `SecurityConformanceTest.screenOffAndGoingToTheBackgroundLockAtOnce`, device check **A1** |
| M3 | A sheet never extends the main app's deadline | `SecurityConformanceTest.aSheetUnlockNeverOpensTheMainApp`, `RealCoreSessionTest.aSheetUnlockArmsTheBackgroundDeadlineAndSheetActivityNeverExtendsIt` |
| M4 | Clipboard: sensitive flag, timed wipe, wipe on lock, wipe after process death | `SecurityConformanceTest.pairingTicketCopyIsSensitive`, `ClipboardSinkModeTest.theTimerAsksRustToExpireTheClipAtItsTtlAndArmsTheAlarm`, `ClipboardWipeTest.unreadableClipIsClearedAfterProcessRestart` |
| M5 | A fresh biometric or passphrase for every re-authenticated call, no key caching | `SecurityConformanceTest.everyGatedCallReauthenticatesFreshAndNeverWithTheDeviceKey`, `ProtectionProviderTest.aGatedCallWithACachedKeyAndNoNewSignatureFails` |
| M6 | Risk acknowledgement shown before acknowledged calls | `SecurityConformanceTest.aPlaintextExportNeedsTheRiskAcknowledgementInItsTicket`, `ReauthenticationDialogsTest.theBoxStartsUntickedEveryTimeTheDialogOpens` |
| M7 | Sign-in, set-up and sponsor approvals cancelled on lock | `SecurityConformanceTest.theCodeComparisonIsRefusedByALock`, `SponsorSessionsTest.everyLockCancelsTheSession`, `CustomTabsSignInLauncherTest.aLockEndsThePendingSignIn`, `RealCoreSessionTest.aLockResolvesAPendingApprovalAsRefusedAndEndsTheSignIn` |
| M8 | Caches wiped and detail views closed on lock | `SecurityConformanceTest.lockDismissesEveryOpenScreen`, `ItemDetailScreenTest.aLockEmptiesTheScreen`, `WebsiteIconsTest.theCacheIsEmptyAfterALockAndTheOptInIsReadAgain` |
| M9 | Results that arrive after a lock are dropped | `SecurityConformanceTest.noSecretIsShownOrReturnedAfterALock`, `SecurityConformanceTest.aLockDuringAnUnlockWins`, `RepositoryEpochGuardTest.aLockDuringTheCallDropsEverySecretResultAndOnlyThose` |
| M10 | Autofill: trusted browsers, pinned app certificates, confirmed overrides, never an unpinned fill | `crates/dern-mobile/tests/autofill.rs::a_browser_with_the_wrong_certificate_is_only_an_app`, `crates/dern-mobile/tests/autofill.rs::an_unpinned_app_login_needs_a_confirmation_then_a_pin`, `crates/dern-mobile/tests/autofill.rs::an_override_releases_and_is_recorded`, `crates/dern-mobile/tests/reauth.rs::an_app_the_user_trusts_names_its_site_until_it_is_removed`, `TrustedAppsTest.anAppIsTrustedOnlyAfterTheWarningAndTheProof`, device check **A6** |
| M11 | Passkey origin from caller verification, user verification from a CryptoObject | `PasskeyCallerTest.aBrowserPassesItsStatedOriginToRust`, `PresenceKeyModeTest.everyModeHasItsOwnAlias`, device checks **A3** and **A4** |
| M12 | No keyboard learning in any secret field | `SecurityConformanceTest.everySecretFieldTurnsKeyboardLearningOffInBothStates`, `SheetInputConfigurationTest.showingAPasswordKeepsTheFlagsAndOnlyChangesTheVariation`, device check **A5** |
| M13 | Screen capture blocked, recents hidden, privacy shield | `SecurityConformanceTest.theWindowIsSecureAndTheScreenshotOptInEndsAtTheNextLock`, `MainActivityTest.theShieldShowsOnPauseAndHidesOnResume`, `DeviceSecurityTest.theMainWindowIsSecureAndAccessibilitySensitive`, device check **A2** |
| M14 | Website icons off by default, from URL bindings only, no item or private hosts | `SecurityConformanceTest.websiteIconsAreOffByDefaultAndNoneIsFetched`, `crates/dern-mobile/tests/autofill.rs::icon_redirects_and_bodies_are_checked` |
| M15 | The device key needs strong biometrics or the screen lock; biometric-only keys refused without class 3 | `DeviceSecurityTest.theKeystoreSealsTheDeviceKeyBehindTheScreenLock`, `OnboardingViewModelTest.aBiometricOnlyKeyNeedsStrongBiometrics`, device check **A3** |

## Flutter Android audit commits

| Commit | Fix | Proved by |
| --- | --- | --- |
| 4f051183e | Wipe a sensitive clip even after Android kills the app | `ClipboardWipeTest.unreadableClipIsClearedAfterProcessRestart`, `ClipboardSinkModeTest.anOverdueSinkClipAsksRustRatherThanClearingItself` |
| e144a1d41 | Copy pairing tickets as sensitive | `SecurityConformanceTest.pairingTicketCopyIsSensitive`, `RealCorePairingTest.pairingTicketCopyIsSensitiveBeforeSetUp` |
| 95f509902 | Refuse a biometric-only device key without strong biometrics | `OnboardingViewModelTest.aBiometricOnlyKeyNeedsStrongBiometrics`, device check **A3** |
| bff0cf192 | The current unlock secret before a protection change | `KeyringProtectionTest.noProofMeansNoChange`, `KeyringProtectionTest.aWrongCurrentPassphraseChangesNothing` |
| c700f25af | Re-authenticate before an encrypted backup | `RepositoryReauthenticationTest.everyGatedMethodPassesItsTicketToTheTicketTakingCall`, `RealCoreRepositoryTest.rustRefusesEveryGatedOperationWithoutAnUnlockedKeyring` |
| e977f9858 | Re-authenticate before a PDS purge | `PdsPurgeViewModelTest.aSignedInPurgeReauthenticatesDeletesTheKeystoreKeyThenResetsAndPublishesTheSummary`, `SecurityConformanceTest.aPurgeIsRefusedUnlessTheTypedDidMatchesExactly` |
| c59ea30bc | No add-device approval after a lock | `SponsorSessionsTest.anApprovalAfterALockIsRefused`, `SponsorSessionsTest.everyLockCancelsTheSession` |
| 7eb80424b | Never match or save an unpinned app binding | `crates/dern-mobile/tests/autofill.rs::an_unpinned_app_login_needs_a_confirmation_then_a_pin`, `crates/dern-mobile/src/autofill.rs::unpinned_app_logins_are_listed_only_for_confirmation` |
| a8c68194e | Imported unpinned app logins only behind a pinning confirmation | `crates/dern-mobile/tests/autofill.rs::an_unpinned_app_login_needs_a_confirmation_then_a_pin`, device check **A6** |
| c3c843d72 | Confirm before a manual fill gives a secret to another site | `crates/dern-mobile/tests/autofill.rs::an_override_releases_and_is_recorded`, device check **A6** |
| f7541c06e | Confirm before process-text returns a secret | `crates/dern-mobile/tests/autofill.rs::hand_picked_fields_are_masked_and_secrets_bound_to_the_target`, device check **A6** |
| f42ecd445 | Confirm before process-text copies a secret | `crates/dern-mobile/tests/autofill.rs::a_hand_picked_copy_is_bound_to_the_target_and_copied_by_rust`, device check **A6** |
| 6103ec9c7 | Identity fills only to reachable fields near the focus | `StructureTest.identityFieldsStayNearTheFocusedField` |
| 4e29afe42 | Skip tiny and off-screen fields | `StructureTest.tinyAndOffScreenFieldsAreHidden` |
| dd521efcd | Fill a login just generated for an unrecognised field | `crates/dern-mobile/tests/autofill.rs::a_saved_password_updates_a_login_and_keeps_the_rest`, device check **A6** |
| 408c8e1cb | Spreadsheet-safe CSV by default | `PlaintextExportViewModelTest.exactCsvIsOffByDefaultAndTheExportAsksForSpreadsheetSafeCsv`, `crates/dern-import/src/backup.rs::default_csv_mode_neutralises_formulas_unless_exact_is_requested` |
| 1c1127cca | Keep the idle deadline across background trips | `RealCoreSessionTest.aBackgroundTripDoesNotExtendTheDeadline`, `SecurityConformanceTest.idleLockFiresWithNoCallArrivingAndTheWakeAlarmFollowsRust` |
| d461949cf | The idle lock locks the client, not only the screen | `SecurityConformanceTest.idleLockFiresWithNoCallArrivingAndTheWakeAlarmFollowsRust`, `RealCoreSessionTest.afterTheDeadlineTheNextRepositoryCallIsLockedWithoutAnyAlarm` |
| 8c395bb50 | Dismiss pushed screens and shield every route on lock | `SecurityConformanceTest.lockDismissesEveryOpenScreen`, `RootContentTest.aRootFromBeforeTheLatestLockIsShielded` |
| 7cd20eb05 | The lock-screen passphrase out of keyboard learning | `SecurityConformanceTest.everySecretFieldTurnsKeyboardLearningOffInBothStates`, `LockScreenTest.thePassphraseFieldPassesTheSecretFieldChecksInPlace` |
| 20db3237c | `#Env` secret values obscured and out of keyboard learning | `ItemEditorScreenTest.envKeysAndValuesTurnLearningOff` |
| dae351832 | Every passphrase and token field out of keyboard learning | `DernSecretEditTextTest.maskedFieldsAskForAPasswordWithoutLearningOrSuggestions`, `OAuthPendingCardTest.theCallbackFieldTurnsKeyboardLearningAndSuggestionsOff`, `TransferScreensTest.thePastedImportDataFieldHasNoLearningOrSuggestions` |
| 9d4438e1e | Website icons off until the user opts in | `SecurityConformanceTest.websiteIconsAreOffByDefaultAndNoneIsFetched`, `AppearanceAndHubTest.websiteIconsAreOffByDefaultAndTheSwitchDisclosesGoogle` |
| 3b5c8d368 | Never fetch icons from an item's own host | `crates/dern-mobile/tests/autofill.rs::website_icons_are_off_by_default_and_fetch_only_from_the_service` |
| b36c8f931 | Icons only from URL bindings | `crates/dern-mobile/tests/autofill.rs::website_icons_are_off_by_default_and_fetch_only_from_the_service`, `WebsiteIconsTest.anItemWithoutAnIconIsRememberedAsAMonogram` |
| 7ab8b0a9a | Ignore icon choices saved before the opt-in | `RealCoreWebsiteIconsTest.aLegacyShowWebsiteIconsAloneLeavesRustOff` |
| 73cf3d107 | Refuse sandbox backups before asking for the passphrase (the native app has no sandbox; a backup asks only once a document is picked) | `BackupViewModelTest.aPassphraseUserTypesTheirPassphraseAfterPicking` |
| b269ec505 | The purge confirmed with the current passphrase | `PdsPurgeViewModelTest.aWrongPassphraseShowsRustsMessageAndPurgesNothing` |
| 578336b1b | The purge summary survives the lock's navigation reset | `PdsPurgeViewModelTest.theSummaryOutlivesTheSheetThatStartedThePurge` |
| 0dc2ef5a8 | The purge summary survives the device reset | `PdsPurgeViewModelTest.theSummaryOutlivesTheSheetThatStartedThePurge`, `PdsPurgeViewModelTest.aSignedOutPurgeSignsInPreviewsAndResetsThisDevice` |
| 3c8cb11d9 | Cancel a pending sign-in when the session is wiped | `CustomTabsSignInLauncherTest.aLockEndsThePendingSignIn`, `RealCoreSessionTest.aLockResolvesAPendingApprovalAsRefusedAndEndsTheSignIn` |
| 901ec8717 | Autofill sees the signing certificate of launcher apps | `crates/dern-mobile/src/autofill.rs::apps_match_package_and_certificate_pins`, device check **A6** |
