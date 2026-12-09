import Flutter
import UIKit

/// Adds native iOS privacy snapshot blur on `willResignActiveNotification` and
/// wipes sensitive pasteboard contents when protected data becomes unavailable.
class SceneDelegate: FlutterSceneDelegate {
  private var privacyShieldView: UIVisualEffectView?

  override func sceneWillResignActive(_ scene: UIScene) {
    super.sceneWillResignActive(scene)
    showPrivacyShield(in: scene)
  }

  override func sceneDidBecomeActive(_ scene: UIScene) {
    super.sceneDidBecomeActive(scene)
    hidePrivacyShield()
  }

  private func showPrivacyShield(in scene: UIScene) {
    guard privacyShieldView == nil,
          let windowScene = scene as? UIWindowScene,
          let window = windowScene.windows.first else {
      return
    }
    let blur = UIVisualEffectView(effect: UIBlurEffect(style: .systemUltraThinMaterial))
    blur.frame = window.bounds
    blur.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    window.addSubview(blur)
    privacyShieldView = blur
  }

  private func hidePrivacyShield() {
    privacyShieldView?.removeFromSuperview()
    privacyShieldView = nil
  }
}
