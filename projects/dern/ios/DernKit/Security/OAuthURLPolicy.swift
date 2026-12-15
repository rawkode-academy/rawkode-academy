import Foundation

/// Decides which sign-in URLs Dern may open in a browser.
///
/// Only `https` URLs with a host and no user information are allowed. The
/// loopback callback is received by Rust's listener, not through this URL,
/// so there is never a reason to open `http`, `file`, `javascript` or a
/// custom scheme here.
public enum OAuthURLPolicy {
    /// Returns the URL to open, or `nil` when the string is not an allowed
    /// sign-in URL.
    public static func allowedURL(_ urlString: String) -> URL? {
        guard let components = URLComponents(string: urlString),
              let scheme = components.scheme,
              scheme.lowercased() == "https",
              let host = components.host,
              !host.isEmpty,
              components.user == nil,
              components.password == nil,
              let url = components.url else {
            return nil
        }
        return url
    }

    /// Returns whether `urlString` is an allowed sign-in URL.
    public static func isAllowed(_ urlString: String) -> Bool {
        allowedURL(urlString) != nil
    }
}
