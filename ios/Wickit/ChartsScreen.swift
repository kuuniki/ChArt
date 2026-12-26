import SwiftUI
import UIKit

/// Wickit's own page, edge to edge. It handles the notch itself (env(safe-area-inset-*)).
struct ChartsScreen: View {
    let change: () -> Void
    @StateObject private var page: Page
    @Environment(\.scenePhase) private var phase

    init(server: URL, change: @escaping () -> Void) {
        self.change = change
        _page = StateObject(wrappedValue: Page(server: server))
    }

    var body: some View {
        ZStack {
            Color.ground.ignoresSafeArea()
            WebView(view: page.view)
                .ignoresSafeArea()
            if let problem = page.problem {
                Plain(title: "Cannot reach your Wickit", text: problem) {
                    Button("Try again") { page.load() }
                        .buttonStyle(BigButton())
                    Button("Change address", action: change)
                        .buttonStyle(BigButton(quiet: true))
                }
            } else if !page.shown {
                Color.ground.ignoresSafeArea()
                Mark()
            }
        }
        .sheet(item: $page.file) { file in
            ShareSheet(url: file.url)
                .presentationDetents([.medium, .large])
        }
        .onAppear {
            page.change = change
        }
        .onChange(of: phase) { _, now in
            // Tailscale was probably switched on in the meantime.
            if now == .active && page.problem != nil { page.load() }
        }
    }
}

/// The share sheet, for a picture of a chart or a backup: save it to Files or Photos, or send it on.
private struct ShareSheet: UIViewControllerRepresentable {
    let url: URL

    func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: [url], applicationActivities: nil)
    }

    func updateUIViewController(_ controller: UIActivityViewController, context: Context) {}
}
