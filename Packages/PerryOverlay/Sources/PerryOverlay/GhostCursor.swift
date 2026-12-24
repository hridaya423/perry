import SwiftUI

struct GhostCursorLayer: View {
    @ObservedObject var state: PerryCursorState
    let screenFrame: CGRect

    private var cursorsOnThisScreen: [PerryExternalCursor] {
        state.externalSecondaryCursors.filter { cursor in
            screenFrame.contains(cursor.screenLocation)
        }
    }

    var body: some View {
        ForEach(cursorsOnThisScreen) { cursor in
            ghostCursor(cursor)
        }
    }

    @ViewBuilder
    private func ghostCursor(_ cursor: PerryExternalCursor) -> some View {
        let local = PerryOverlaySpace.localPoint(cursor.screenLocation, in: screenFrame)
        let position = PerryOverlaySpace.characterCenter(pointingAt: local, size: 30)
        let color = perryAccentColor(cursor.accentHex)
        ZStack {
            PerryCharacter(mood: .working, size: 30, pointing: true)
                .shadow(color: color.opacity(0.55), radius: 8, x: 0, y: 0)
                .position(position)
                .transition(.opacity.combined(with: .scale(scale: 0.92)))

            if let caption = cursor.caption?.trimmingCharacters(in: .whitespacesAndNewlines),
               !caption.isEmpty {
                PerryAnchoredCaption(
                    caption: caption,
                    anchor: CGRect(x: position.x - 15, y: position.y - 15, width: 30, height: 30),
                    avoiding: state.captionLayout(in: screenFrame).obstacles,
                    screenFrame: screenFrame
                )
            }
        }
        .animation(PerryOverlayTheme.Motion.travelFast, value: cursor.screenLocation)
    }
}
