import Foundation

/// The address of someone's own Wickit. None is built in: it is typed once and kept on the phone.
enum ServerAddress {
    static let key = "server"

    /// "nas.example.ts.net:8446" and a whole link copied from the browser both become
    /// "https://nas.example.ts.net:8446". Nil when it is no address Wickit could be at.
    static func read(_ typed: String) -> URL? {
        var text = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.isEmpty { return nil }
        if !text.contains("://") { text = "https://" + text }
        guard let parts = URLComponents(string: text),
              let scheme = parts.scheme?.lowercased(),
              let host = parts.host?.lowercased()
        else { return nil }
        let here = host == "localhost" || host == "127.0.0.1"
        // The sign-in cookie needs https. Plain http is only for a server on this very machine.
        guard scheme == "https" || (scheme == "http" && here), here || host.contains(".") else { return nil }
        var clean = URLComponents()
        clean.scheme = scheme
        clean.host = host
        clean.port = parts.port == (scheme == "https" ? 443 : 80) ? nil : parts.port
        return clean.url
    }

    /// Whether a Wickit answers there.
    static func answers(_ server: URL) async -> Bool {
        let request = URLRequest(url: server.appendingPathComponent("healthz"),
                                 cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 10)
        guard let (data, response) = try? await URLSession.shared.data(for: request),
              (response as? HTTPURLResponse)?.statusCode == 200
        else { return false }
        return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines) == "ok"
    }

    /// "nas.example.ts.net:8446", for showing.
    static func short(_ server: URL) -> String {
        (server.host ?? "") + (server.port.map { ":\($0)" } ?? "")
    }
}
