import DernKit

#if canImport(UIKit)
/// The clipboard every copy in the app goes through: sensitive clips are
/// `localOnly`, expire, and are wiped on lock (`ClipboardManager`).
///
/// Release builds always use the system pasteboard. Debug builds let the
/// UI-test fixture (`-DernUITestFixture`) swap in a recording pasteboard, so
/// XCUITests can check a copy's options and its wipe on lock without reading
/// the real pasteboard.
@MainActor
enum AppClipboard {
    #if DEBUG
    static var manager: ClipboardManager = .shared
    #else
    static let manager: ClipboardManager = .shared
    #endif
}
#endif
