import SwiftUI
import UIKit
import WebKit

struct WebView: UIViewRepresentable {
    let view: WKWebView

    func makeUIView(context: Context) -> WKWebView { view }
    func updateUIView(_ view: WKWebView, context: Context) {}
}

/// A file the page handed out.
struct SavedFile: Identifiable {
    let url: URL
    var id: URL { url }
}

/// The web view and everything a browser would have done around it.
@MainActor
final class Page: NSObject, ObservableObject {
    /// What stands in the way of showing Wickit.
    @Published var problem: String?
    /// The first page is there.
    @Published var shown = false
    /// A download to pass on.
    @Published var file: SavedFile?

    let server: URL
    let view: WKWebView
    var change: () -> Void = {}
    private var saving: [ObjectIdentifier: URL] = [:]

    init(server: URL) {
        self.server = server
        let setup = WKWebViewConfiguration()
        // The page reads this to know that it is in the app (web/src/lib/shell.ts).
        setup.applicationNameForUserAgent = "WickitApp/1.0"
        setup.allowsInlineMediaPlayback = true
        // Pinching is for the chart, never for the whole screen.
        let still = """
            var tag = document.querySelector('meta[name=viewport]');
            if (tag) tag.content += ', maximum-scale=1, user-scalable=no';
            """
        setup.userContentController.addUserScript(
            WKUserScript(source: still, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        view = WKWebView(frame: .zero, configuration: setup)
        super.init()
        setup.userContentController.add(Relay(self), name: "wickit")
        view.navigationDelegate = self
        view.uiDelegate = self
        view.isOpaque = false
        view.backgroundColor = UIColor(named: "Ground")
        view.scrollView.backgroundColor = UIColor(named: "Ground")
        view.scrollView.contentInsetAdjustmentBehavior = .never
        view.scrollView.bounces = false
        view.allowsLinkPreview = false
        #if DEBUG
        view.isInspectable = true
        #endif
        load()
    }

    func load() {
        problem = nil
        view.load(URLRequest(url: server, timeoutInterval: 20))
    }

    /// Same scheme, host and port as the server.
    private func ours(_ url: URL) -> Bool {
        let port = { (u: URL) in u.port ?? (u.scheme == "http" ? 80 : 443) }
        return url.scheme == server.scheme && url.host?.lowercased() == server.host && port(url) == port(server)
    }

    /// Everything that is not Wickit opens in Safari.
    private func elsewhere(_ url: URL) {
        if ["http", "https", "mailto"].contains(url.scheme ?? "") { UIApplication.shared.open(url) }
    }

    private func failed(_ error: Error) {
        let error = error as NSError
        // Stopped on purpose: a newer load, or an answer that became a download.
        if error.domain == NSURLErrorDomain && error.code == NSURLErrorCancelled { return }
        if error.domain == "WebKitErrorDomain" && error.code == 102 { return }
        problem = "Check that Tailscale is on, then try again. \(ServerAddress.short(server)) did not answer."
    }
}

extension Page: WKNavigationDelegate {
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        if action.shouldPerformDownload { return .download }
        guard let url = action.request.url else { return .cancel }
        if ["blob", "data", "about"].contains(url.scheme ?? "") { return .allow }
        if action.targetFrame?.isMainFrame != false && !ours(url) {
            elsewhere(url)
            return .cancel
        }
        return .allow
    }

    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        let http = response.response as? HTTPURLResponse
        if http?.value(forHTTPHeaderField: "Content-Disposition")?.hasPrefix("attachment") == true { return .download }
        // Tailscale answers, but Wickit behind it does not.
        if response.isForMainFrame, let status = http?.statusCode, status >= 500 {
            problem = "\(ServerAddress.short(server)) answers, but Wickit is not running behind it (error \(status))."
            return .cancel
        }
        return response.canShowMIMEType ? .allow : .download
    }

    func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
        download.delegate = self
    }

    func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
        download.delegate = self
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        shown = true
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        failed(error)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        failed(error)
    }

    /// iOS took the page's memory back while the app was in the background.
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        shown = false
        load()
    }
}

extension Page: WKUIDelegate {
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if let url = action.request.url {
            if ours(url) { webView.load(action.request) } else { elsewhere(url) }
        }
        return nil
    }
}

extension Page: WKDownloadDelegate {
    func download(_ download: WKDownload, decideDestinationUsing response: URLResponse,
                  suggestedFilename: String) async -> URL? {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appendingPathComponent(suggestedFilename)
        saving[ObjectIdentifier(download)] = file
        return file
    }

    func downloadDidFinish(_ download: WKDownload) {
        if let url = saving.removeValue(forKey: ObjectIdentifier(download)) { file = SavedFile(url: url) }
    }

    func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) {
        saving.removeValue(forKey: ObjectIdentifier(download))
    }
}

extension Page: WKScriptMessageHandler {
    /// The page asks for something only the app can do. So far: the address screen.
    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame,
              message.frameInfo.securityOrigin.host == server.host,
              (message.body as? [String: Any])?["type"] as? String == "server"
        else { return }
        change()
    }
}

/// WebKit keeps its message handlers for good; this keeps it from keeping the page too.
private final class Relay: NSObject, WKScriptMessageHandler {
    private weak var page: Page?

    init(_ page: Page) { self.page = page }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        page?.userContentController(controller, didReceive: message)
    }
}
