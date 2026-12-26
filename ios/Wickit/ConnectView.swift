import SwiftUI
import UIKit

/// Asks where Wickit is, and only keeps an address where one answers.
struct ConnectView: View {
    let saved: String
    let cancel: (() -> Void)?
    let done: (URL) -> Void

    @State private var typed = ""
    @State private var busy = false
    @State private var problem = ""
    @FocusState private var typing: Bool

    var body: some View {
        Plain(title: "Connect to your Wickit",
              text: "Enter the address you open Wickit with in Safari. Tailscale has to be on.") {
            TextField("Address", text: $typed, prompt: Text(verbatim: "nas.example.ts.net:8446").foregroundColor(.ash))
                .accessibilityIdentifier("address")
                .keyboardType(.URL)
                .textContentType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.go)
                .focused($typing)
                .onSubmit(connect)
                .multilineTextAlignment(.center)
                .foregroundStyle(Color.linen)
                .padding(.horizontal, 12)
                .frame(height: 48)
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(Color.edge))
            Button(busy ? "Connecting…" : "Connect", action: connect)
                .buttonStyle(BigButton())
                .disabled(busy || typed.trimmingCharacters(in: .whitespaces).isEmpty)
            Button("Paste address") {
                if let text = UIPasteboard.general.url?.absoluteString ?? UIPasteboard.general.string {
                    typed = text
                    connect()
                }
            }
            .buttonStyle(BigButton(quiet: true))
            .disabled(busy)
            if let cancel {
                Button("Cancel", action: cancel)
                    .frame(minHeight: 44)
                    .foregroundStyle(Color.linen)
            }
            Text(problem)
                .foregroundStyle(Color.rose)
                .frame(minHeight: 44, alignment: .top)
        }
        .onAppear { typed = saved }
    }

    private func connect() {
        guard !busy else { return }
        guard let server = ServerAddress.read(typed) else {
            problem = "That is not an address Wickit can use. It looks like nas.example.ts.net:8446."
            return
        }
        busy = true
        problem = ""
        typing = false
        Task {
            let there = await ServerAddress.answers(server)
            busy = false
            if there {
                done(server)
            } else {
                problem = "No Wickit answered at \(ServerAddress.short(server)). Check the address, and that Tailscale is on."
            }
        }
    }
}
