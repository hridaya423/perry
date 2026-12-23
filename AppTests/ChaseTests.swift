import AppKit
import PerryBrain
@testable import Perry
import XCTest

@MainActor
final class ChaseTests: XCTestCase {
    private func picture(_ draw: (CGContext) -> Void) throws -> CGImage {
        let context = try XCTUnwrap(CGContext(data: nil, width: 800, height: 600, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue))
        context.setFillColor(CGColor(red: 0.17, green: 0.53, blue: 0.82, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: 800, height: 600))
        draw(context)
        return try XCTUnwrap(context.makeImage())
    }

    func testAThingIsKnownByItsColorAndSize() throws {
        let image = try picture { context in
            context.setFillColor(.white)
            context.fillEllipse(in: CGRect(x: 280, y: 180, width: 40, height: 40))
            context.fill(CGRect(x: 500, y: 100, width: 3, height: 3))
        }
        let chase = try XCTUnwrap(Chase(at: CGPoint(x: 300, y: 400), in: image))
        XCTAssertEqual(Double(chase.area), .pi * 400, accuracy: 80)
        XCTAssertEqual(chase.color.r, 255)
        XCTAssertNil(Chase(at: CGPoint(x: 10, y: 10), in: image), "that is the background")
        XCTAssertNil(Chase(at: CGPoint(x: 501, y: 498), in: image), "that is a speck")
        XCTAssertNil(Chase(at: CGPoint(x: 900, y: 10), in: image))
    }

    func testStepsThatRepeat() throws {
        let chase = try XCTUnwrap(Spot("chase 412,310 30 times"))
        XCTAssertEqual([chase.action], [.chase])
        XCTAssertEqual(chase.point, CGPoint(x: 412, y: 310))
        XCTAssertEqual(chase.amount, 30)
        XCTAssertEqual(Spot(chase.told), chase)
        XCTAssertNil(try XCTUnwrap(Spot("chase 412, 310")).amount)
        XCTAssertEqual(NamedStepsTool.parse("click 412,310 3 times")?.count, 3)
        XCTAssertEqual(NamedStepsTool.parse("press Next 4 times"), Array(repeating: .press("Next"), count: 4))
        XCTAssertEqual(NamedStepsTool.parse("write it 4 times"), [.type("it 4 times")])
    }

    func testADragHasTwoPlaces() throws {
        let drag = try XCTUnwrap(Spot("drag 412,310 to 600,480"))
        XCTAssertEqual([drag.action], [.drag])
        XCTAssertEqual([drag.point, drag.end], [CGPoint(x: 412, y: 310), CGPoint(x: 600, y: 480)])
        XCTAssertEqual(Spot("Drag from (412, 310) to (600, 480)"), drag)
        XCTAssertEqual(Spot(drag.told), drag)
        XCTAssertEqual(drag.receipt, "Dragged from 412, 310 to 600, 480.")
        let held = try XCTUnwrap(Spot("shift drag 1,2 to 3,4"))
        XCTAssertEqual(held.held, ["shift"])
        XCTAssertEqual(Spot(held.told), held)
        for text in ["drag 412,310", "drag 412,310 to 412,310", "drag the file to Box"] { XCTAssertNil(Spot(text), text) }
    }

    func testADragLetsGoWhereItEnds() {
        for end in [CGPoint(x: 103, y: 100), CGPoint(x: 900, y: 700)] {
            let path = Drag.path(from: CGPoint(x: 100, y: 100), to: end)
            XCTAssertEqual(path.prefix(2).map(\.0), [.mouseMoved, .leftMouseDown])
            XCTAssertEqual(path.filter { $0.0 == .leftMouseUp }.map(\.1), [end])
            XCTAssertEqual(path.last?.0, .leftMouseUp)
            XCTAssertEqual(path.dropLast().last?.1, end, "at rest before it lets go")
            XCTAssertLessThanOrEqual(path.count, 30)
        }
    }

    /// PERRY_CHASE=1 opens a reaction game in Safari on the test Mac: 30 targets, each somewhere new, and the page keeps the time.
    func testLiveReactionGame() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_CHASE"] == "1" else { throw XCTSkip("Set PERRY_CHASE=1 to run.") }
        let page = URL(filePath: "/tmp/perry-aim.html")
        try Data(Self.game.utf8).write(to: page)
        let safari = try XCTUnwrap(NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.Safari"))
        for round in 1...3 {
            let configuration = NSWorkspace.OpenConfiguration()
            configuration.activates = true
            _ = try await NSWorkspace.shared.open([page], withApplicationAt: safari, configuration: configuration)
            try await Task.sleep(for: .seconds(2))
            let front = await EnvironmentProbe.frontmostTarget(), runID = UUID(), observations = AgentObservationStore()
            guard front.bundleID == "com.apple.Safari", let (camera, image) = await NamedStepsTool.camera(front, runID: runID) else { return XCTFail("Safari isn't in front") }
            let window = camera.target, fitted = ModelImage.limitingLongEdge(image)
            observations.begin("play the game", seesPictures: true, runID: runID)
            observations.store(.init(index: ElementIndex(elements: []), window: window, screenshotData: ModelImage.jpeg(fitted, quality: 0.85),
                                     windowBoundsAX: CGRect(x: window.x, y: window.y, width: window.width, height: window.height),
                                     imageSize: CGSize(width: fitted.width, height: fitted.height)), runID: runID)
            let target = try XCTUnwrap(Self.center(of: fitted), "no target in the picture")
            let service = ScreenWorkerService(configuration: nil)
            let tool = NamedStepsTool(worker: ToolWorkerContext(workers: service, lease: ForegroundWorkerLease(), observations: observations))
            let start = ContinuousClock.now
            let result = try await tool.run(
                ToolCall(id: "chase", name: "ui.do", arguments: .object(["steps": .array([.string("chase \(Int(target.x)),\(Int(target.y)) 31 times")]), "say": .string("")])),
                context: ToolContext(surface: .agent, runID: runID))
            let took = start.duration(to: .now) / .milliseconds(1)
            let text = result.content.compactMap { if case .text(let text) = $0 { text } else { nil } }.joined(separator: " ")
            let title = await EnvironmentProbe.frontmostTarget().windowTitle ?? ""
            print("EYES chase round \(round) | \(title) | \(Int(took)) ms in all | \(text.prefix(300))")
            XCTAssertTrue(title.contains("30 hits 0 misses"), title)
            try? await service.shutdown()
        }
    }

    /// The middle of the largest near-white disc below the toolbar, which is the bull's-eye.
    private static func center(of image: CGImage) -> CGPoint? {
        guard let grey = WindowEyes.grey(image, width: image.width, height: image.height) else { return nil }
        for y in stride(from: 160, to: image.height - 20, by: 4) {
            for x in stride(from: 20, to: image.width - 20, by: 4) where grey[y * image.width + x] > 245 {
                if let chase = Chase(at: CGPoint(x: x, y: y), in: image), (500...4000).contains(chase.area) { return CGPoint(x: x + 2, y: y + 6) }
            }
        }
        return nil
    }

    private static let game = """
    <!doctype html><meta charset=utf-8><title>ready</title>
    <style>body{margin:0;background:#2b87d1;height:100vh;overflow:hidden;font:20px -apple-system;color:#fff}h1{text-align:center;margin:12px;font-size:22px}
    svg{position:absolute;width:100px;height:100px;cursor:pointer}</style>
    <h1>Remaining <span id=n>30</span></h1>
    <svg id=t viewBox="0 0 100 100"><circle cx=50 cy=50 r=50 fill="#95c3e8"/><circle cx=50 cy=50 r=36 fill="#2b87d1"/><circle cx=50 cy=50 r=20 fill="#fff"/></svg>
    <script>
    const t=document.getElementById('t'),times=[];let left=30,last=0,missed=0,isOn=false
    const move=()=>{t.style.left=Math.random()*(innerWidth-120)+10+'px';t.style.top=80+Math.random()*(innerHeight-200)+'px'}
    t.style.left='300px';t.style.top='200px'
    t.addEventListener('mousedown',e=>{e.stopPropagation();const now=performance.now()
     if(!isOn){isOn=true;last=now;move();return}
     times.push(now-last);last=now;left--;document.getElementById('n').textContent=left
     if(!left){t.remove();const s=[...times].sort((a,b)=>a-b);document.title=`30 hits ${missed} misses mean ${(times.reduce((a,b)=>a+b)/30).toFixed(1)} median ${s[15].toFixed(1)} max ${s[29].toFixed(1)} ms`;return}
     move()})
    document.addEventListener('mousedown',()=>missed++)
    </script>
    """
}
