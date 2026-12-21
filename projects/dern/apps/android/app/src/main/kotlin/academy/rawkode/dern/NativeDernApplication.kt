package academy.rawkode.dern

/**
 * The native app's application, as the manifest names it. [DernApplication]
 * does the work: its client is made with `withSession`, so Rust keeps the
 * idle and background deadlines and every lock reaches Kotlin through the
 * lock listener.
 */
class NativeDernApplication : DernApplication()
