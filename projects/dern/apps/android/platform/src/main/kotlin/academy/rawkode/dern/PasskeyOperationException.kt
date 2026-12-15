package academy.rawkode.dern

/**
 * A passkey operation for account recovery failed or was cancelled.
 * [description] is the message the app shows the user.
 */
class PasskeyOperationException(val description: String) : Exception()
