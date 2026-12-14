package academy.rawkode.dern

/**
 * Returns whether the window of the activity named [activityClassName] may
 * drop `FLAG_SECURE`. The user's "allow screenshots" opt-in only applies to the
 * main app window, [MAIN_ACTIVITY_CLASS]: autofill, save, credential and
 * process-text sheets, and any other window, stay secure whatever the opt-in
 * says.
 */
internal fun screenCaptureAllowed(activityClassName: String, screenshotsAllowed: Boolean): Boolean =
    screenshotsAllowed && activityClassName == MAIN_ACTIVITY_CLASS
