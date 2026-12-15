import Foundation

/// Decides which app extension points Dern lets the system use inside the app.
///
/// Third-party (custom) keyboards are refused, so every input in the app,
/// revealed secrets and open-field values included, is typed on the system
/// keyboard, which keeps secure and no-learning fields out of its dictionary.
/// The app delegate passes `UIApplication.ExtensionPointIdentifier.rawValue`.
public enum ExtensionPointPolicy {
    /// `UIApplication.ExtensionPointIdentifier.keyboard.rawValue`.
    public static let keyboardIdentifier = "com.apple.keyboard-service"

    /// Returns whether the extension point may be used in the app.
    public static func allows(extensionPointIdentifier: String) -> Bool {
        extensionPointIdentifier != keyboardIdentifier
    }
}
