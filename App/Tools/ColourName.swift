import Foundation

/// macOS calls the swatches in its colour pop-up "rgb 1 0.149131 0 1", which nobody can pick a colour by.
enum ColourName {
    private static let rgb = #/rgb ([\d.]+) ([\d.]+) ([\d.]+) [\d.]+/#
    private static let plain: [(name: String, red: Double, green: Double, blue: Double)] = [
        ("red", 1, 0.149, 0), ("orange", 1, 0.576, 0), ("yellow", 1, 0.986, 0), ("green", 0, 0.977, 0), ("cyan", 0, 0.991, 1), ("blue", 0.017, 0.198, 1),
        ("magenta", 1, 0.253, 1), ("purple", 0.579, 0.128, 0.573), ("brown", 0.668, 0.475, 0.259), ("white", 1, 1, 1), ("grey", 0.5705, 0.5705, 0.5705), ("black", 0, 0, 0)
    ]

    /// The top row of the pop-up gets the names people use. Every other shade also gets its hex value.
    static func spoken(_ label: String) -> String {
        guard label.hasPrefix("rgb "), let match = label.wholeMatch(of: rgb),
              let red = Double(match.1), let green = Double(match.2), let blue = Double(match.3), max(red, green, blue) <= 1 else { return label }
        if let same = plain.first(where: { colour in
            hypot(hypot(colour.red - red, colour.green - green), colour.blue - blue) < (["white", "grey", "black"].contains(colour.name) ? 0.003 : 0.05)
        }) { return same.name }
        let hex = [red, green, blue].map { String(format: "%02X", Int(($0 * 255).rounded())) }.joined()
        let high = max(red, green, blue), spread = high - min(red, green, blue)
        guard high > 0, spread / high > 0.12 else { return "\(high < 0.45 ? "dark " : high > 0.7 ? "light " : "")grey \(hex)" }
        let turn = high == red ? (green - blue) / spread : high == green ? 2 + (blue - red) / spread : 4 + (red - green) / spread
        let hue = (turn * 60 + 360).truncatingRemainder(dividingBy: 360)
        let names: [(Double, String)] = [(15, "red"), (45, "orange"), (70, "yellow"), (165, "green"), (200, "cyan"), (255, "blue"), (290, "purple"), (345, "pink"), (361, "red")]
        let name = names.first { hue < $0.0 }?.1 ?? "red"
        return "\(high < 0.6 ? "dark " : spread / high < 0.5 ? "light " : "")\(name) \(hex)"
    }
}
