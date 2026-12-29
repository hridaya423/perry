import ApplicationServices
import PerryGuide

enum MenuBarReader {
    static func elements(pid: pid_t) -> [AXElement] {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 1)
        guard let bar = AXQuery.element(app, kAXMenuBarAttribute) else { return [] }
        var openItems: [AXElement] = []
        var barItems: [AXElement] = []
        let barNames = [kAXTitleAttribute, kAXPositionAttribute, kAXSizeAttribute, kAXSelectedAttribute]
        for item in AXQuery.elements(bar, kAXChildrenAttribute) {
            guard let values = AXQuery.batch(item, barNames),
                  let title = values[0] as? String, !title.isEmpty,
                  let origin = AXQuery.point(values[1]), let size = AXQuery.size(values[2]) else { continue }
            let frame = CGRect(origin: origin, size: size)
            barItems.append(entry("menubar:\(title)", .menu, title, frame))
            guard values[3] as? Bool == true else { continue }
            let itemNames = [kAXTitleAttribute, kAXPositionAttribute, kAXSizeAttribute]
            for menu in AXQuery.elements(item, kAXChildrenAttribute) {
                for menuItem in AXQuery.elements(menu, kAXChildrenAttribute) {
                    guard let itemValues = AXQuery.batch(menuItem, itemNames),
                          let label = itemValues[0] as? String, !label.isEmpty,
                          let itemOrigin = AXQuery.point(itemValues[1]), let itemSize = AXQuery.size(itemValues[2]) else { continue }
                    let itemFrame = CGRect(origin: itemOrigin, size: itemSize)
                    guard itemFrame.width > 0 else { continue }
                    openItems.append(entry("menu:\(title)/\(label)", .menuItem, label, itemFrame))
                }
            }
        }
        return openItems + barItems
    }

    private static func entry(_ id: String, _ role: AXElement.Role, _ label: String, _ frame: CGRect) -> AXElement {
        AXElement(
            stableID: id, role: role, label: label,
            frame: AXElementFrame(x: frame.minX, y: frame.minY, width: frame.width, height: frame.height),
            isActionable: true, value: nil, rawRole: role == .menu ? "AXMenuBarItem" : "AXMenuItem",
            subrole: nil, sensitivity: .unknown
        )
    }
}
