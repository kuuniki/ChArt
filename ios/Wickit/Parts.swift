import SwiftUI

/// The colours of web/src/styles/tokens.css that the app's own two screens use.
extension Color {
    static let ground = Color("Ground")
    static let linen = Color(red: 0xec / 255, green: 0xe6 / 255, blue: 0xee / 255)
    static let ash = Color(red: 0xa8 / 255, green: 0x9f / 255, blue: 0xb1 / 255)
    static let seam = Color(red: 0x38 / 255, green: 0x32 / 255, blue: 0x41 / 255)
    static let edge = Color(red: 0x5c / 255, green: 0x53 / 255, blue: 0x6a / 255)
    static let rose = Color(red: 0xe5 / 255, green: 0x65 / 255, blue: 0x7a / 255)
}

/// The candle of web/public/icon.svg.
struct Mark: View {
    var body: some View {
        Canvas { context, size in
            let unit = size.width / 32
            func wick(_ from: CGFloat, _ to: CGFloat, _ colour: Color) {
                var line = Path()
                line.move(to: CGPoint(x: 16 * unit, y: from * unit))
                line.addLine(to: CGPoint(x: 16 * unit, y: to * unit))
                context.stroke(line, with: .color(colour), style: StrokeStyle(lineWidth: 2.5 * unit, lineCap: .round))
            }
            wick(2.5, 9.5, Color("Beeswax"))
            wick(25, 29.5, .linen)
            let body = CGRect(x: 9 * unit, y: 9 * unit, width: 14 * unit, height: 16 * unit)
            context.fill(Path(roundedRect: body, cornerRadius: 2 * unit), with: .color(.linen))
        }
        .frame(width: 48, height: 48)
        .accessibilityHidden(true)
    }
}

/// The big button of the sign-in page: light for the main thing to do, dark for the other.
struct BigButton: ButtonStyle {
    var quiet = false
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.body.weight(.semibold))
            .frame(maxWidth: .infinity, minHeight: 48)
            .foregroundStyle(quiet ? Color.linen : Color.ground)
            .background(quiet ? Color.seam : Color.linen, in: RoundedRectangle(cornerRadius: 6))
            .opacity(!enabled ? 0.45 : configuration.isPressed ? 0.8 : 1)
    }
}

/// A title, a few words and what to do about it, in the middle of the screen.
struct Plain<Content: View>: View {
    let title: String
    let text: String
    @ViewBuilder let content: Content

    var body: some View {
        GeometryReader { screen in
            ScrollView {
                VStack(spacing: 14) {
                    Mark()
                    Text(title)
                        .font(.title2.weight(.bold))
                        .foregroundStyle(Color.linen)
                    Text(text)
                        .foregroundStyle(Color.ash)
                    content
                }
                .multilineTextAlignment(.center)
                .frame(maxWidth: 340)
                .padding(24)
                .frame(maxWidth: .infinity, minHeight: screen.size.height)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .background(Color.ground.ignoresSafeArea())
    }
}
