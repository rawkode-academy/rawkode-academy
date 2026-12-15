package academy.rawkode.dern

/**
 * The native app's application: [DernApplication] with Rust owning the
 * session. Its client is made with `withSession`, so Rust keeps the idle
 * and background deadlines and every lock reaches Kotlin through the lock
 * listener. The Flutter app keeps the legacy [DernApplication] until it is
 * deleted.
 */
class NativeDernApplication : DernApplication() {
    override val rustOwnsSession: Boolean
        get() = true
}
