import Foundation

/// When a scene's privacy cover is shown.
///
/// The cover is opaque and hides an unlocked vault while the scene is not
/// active (so app-switcher snapshots show the cover) and while the screen is
/// being recorded, mirrored or shared. Capture only covers; it never locks.
public struct PrivacyShieldState: Equatable, Sendable {
    /// Whether the scene is in the foreground and active.
    public var sceneIsActive: Bool
    /// Whether the scene's screen is being captured (recording, mirroring, AirPlay).
    public var screenIsCaptured: Bool

    public init(sceneIsActive: Bool = true, screenIsCaptured: Bool = false) {
        self.sceneIsActive = sceneIsActive
        self.screenIsCaptured = screenIsCaptured
    }

    /// Returns whether the cover hides the content of an unlocked vault.
    public func coversContent(isUnlocked: Bool) -> Bool {
        isUnlocked && (!sceneIsActive || screenIsCaptured)
    }
}
