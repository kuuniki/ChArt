import SwiftUI

/// Wickit on the iPhone: the pages of your own server, without a browser around them.
@main
struct WickitApp: App {
    var body: some Scene {
        WindowGroup {
            RootView()
                .preferredColorScheme(.dark)
                .tint(Color("Beeswax"))
        }
    }
}

/// The address screen until there is an address, then the charts.
struct RootView: View {
    @AppStorage(ServerAddress.key) private var saved = ""
    @State private var changing = false

    var body: some View {
        if let server = ServerAddress.read(saved), !changing {
            ChartsScreen(server: server, change: { changing = true })
                .id(server)
        } else {
            ConnectView(saved: saved, cancel: ServerAddress.read(saved) == nil ? nil : { changing = false }) { server in
                saved = server.absoluteString
                changing = false
            }
        }
    }
}
