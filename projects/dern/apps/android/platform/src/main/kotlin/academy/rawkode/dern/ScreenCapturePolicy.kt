package academy.rawkode.dern

/** The only window the "allow screenshots" opt-in applies to. */
internal const val MAIN_ACTIVITY_CLASS = "academy.rawkode.dern.MainActivity"

/**
 * Returns whether the window of the activity named [activityClassName] may
 * drop `FLAG_SECURE`. The user's "allow screenshots" opt-in only applies to the
 * main app window: autofill, save, credential and process-text sheets, and any
 * window not named here, stay secure whatever the opt-in says.
 */
internal fun screenCaptureAllowed(activityClassName: String, screenshotsAllowed: Boolean): Boolean =
    screenshotsAllowed && activityClassName == MAIN_ACTIVITY_CLASS
