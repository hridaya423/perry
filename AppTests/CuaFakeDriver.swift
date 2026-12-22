import Darwin
import Foundation
import XCTest
@testable import Perry

struct CuaFakeCall {
    let driver: String
    let tool: String
    let arguments: [String: Any]

    var elementToken: String? { arguments["element_token"] as? String }
    var text: String? { arguments["text"] as? String }
    var key: String? { arguments["key"] as? String }
    var x: Double? { (arguments["x"] as? NSNumber)?.doubleValue }
    var y: Double? { (arguments["y"] as? NSNumber)?.doubleValue }
    var steps: [[String: Any]] { arguments["steps"] as? [[String: Any]] ?? [] }
}

final class CuaFakeDriver: @unchecked Sendable {
    let directory: URL
    let executableURL: URL
    private let stopsDrivers: Bool

    private static let script = #"""
    #!/bin/sh
    set -eu
    root=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
    printf '%s\n' "$$" > "$root/pid-$$"
    log="$root/requests-$$"
    trap 'exit 0' TERM
    reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$1"; }
    while IFS= read -r line; do
        id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
        case "$line" in
        *'"method":"initialize"'*)
            reply '{}'
            ;;
        *'"method":"notifications'*)
            ;;
        *'"method":"tools'*)
            name=$(printf '%s\n' "$line" | sed -n 's/.*"params":{"name":"\([^"]*\)".*/\1/p')
            if [ -z "$name" ]; then name=$(printf '%s\n' "$line" | sed -n 's/.*"name":"\([^"]*\)".*/\1/p'); fi
            printf '%s\n' "$line" >> "$log"
            wpid=$$
            if [ -f "$root/stable-app" ]; then wpid=4242; fi
            wid=1
            if [ -f "$root/window-id" ]; then wid=$(cat "$root/window-id"); fi
            wx=0
            wy=0
            if [ -f "$root/window-origin" ]; then read -r wx wy < "$root/window-origin" || true; fi
            if [ -f "$root/finder" ]; then bundle=com.apple.finder
            elif [ -f "$root/shared-target" ]; then bundle=fixture.shared
            else bundle="fixture.$wpid"
            fi
            case "$name" in
            check_permissions)
                reply '{"structuredContent":{"accessibility":true,"screen_recording":true,"source":{"attribution":"host","embedded":true}},"content":[]}'
                ;;
            list_windows)
                window=$(printf '{"bundle_id":"%s","pid":%s,"window_id":%s,"title":"Fixture","bounds":{"x":%s,"y":%s,"width":800,"height":600},"z_index":10,"is_on_screen":true,"on_current_space":true}' "$bundle" "$wpid" "$wid" "$wx" "$wy")
                reply "{\"structuredContent\":{\"windows\":[$window]},\"content\":[]}"
                ;;
            get_window_state)
                if [ -f "$root/window-gone" ]; then rm "$root/window-gone"; reply '{"isError":true,"content":[{"type":"text","text":"the window closed while it was being read"}]}'; continue; fi
                image=AQI=
                if [ -f "$root/image.b64" ]; then image=$(cat "$root/image.b64"); fi
                elements=$(printf '{"element_token":"s1:1","role":"AXButton","label":"Save","frame":{"x":%s,"y":%s,"width":80,"height":24}}' "$((wx + 20))" "$((wy + 20))")
                if [ -f "$root/form" ]; then
                    elements='{"element_token":"s1:1","role":"AXTextField","label":"City","frame":{"x":20,"y":20,"width":80,"height":24}},{"element_token":"s1:2","role":"AXTextField","label":"Country","frame":{"x":20,"y":60,"width":80,"height":24}}'
                elif [ -f "$root/finder" ]; then
                    elements="$elements,$(printf '{"element_token":"s1:2","role":"AXTextField","label":"","value":"draft-a.txt","frame":{"x":%s,"y":%s,"width":80,"height":18}}' "$((wx + 20))" "$((wy + 60))")"
                fi
                reply "{\"structuredContent\":{\"snapshot_id\":\"s1\",\"elements\":[$elements]},\"content\":[{\"type\":\"image\",\"data\":\"$image\",\"mimeType\":\"image/png\"}]}"
                ;;
            type_text)
                reply '{"structuredContent":{"effect":"confirmed","verified":true},"content":[]}'
                ;;
            press_key)
                if [ -f "$root/press-delay" ]; then sleep 1; fi
                reply '{"content":[]}'
                ;;
            set_value)
                if [ -f "$root/die-on-set" ]; then rm "$root/die-on-set"; exit 1; fi
                reply '{"content":[]}'
                ;;
            *)
                reply '{"content":[]}'
                ;;
            esac
            ;;
        esac
    done
    """#

    init(stopsDrivers: Bool = true) throws {
        directory = FileManager.default.temporaryDirectory.appendingPathComponent("perry-cua-fake-\(UUID())")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        executableURL = directory.appendingPathComponent("cua-driver")
        try Self.script.trimmingCharacters(in: .whitespacesAndNewlines).write(to: executableURL, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: executableURL.path)
        self.stopsDrivers = stopsDrivers
    }

    var configuration: CuaDriverConfiguration {
        CuaDriverConfiguration(
            executableURL: executableURL,
            capabilityManifestURL: directory.appendingPathComponent("capabilities.yaml"),
            hostBundleID: "dev.perry.PerryTests"
        )
    }

    func makeService() -> ScreenWorkerService {
        ScreenWorkerService(
            configuration: configuration,
            liveConfiguration: CuaLiveConfiguration(mode: .off)
        )
    }

    func mark(_ name: String, contents: String = "") throws {
        try contents.write(to: directory.appendingPathComponent(name), atomically: true, encoding: .utf8)
    }

    func install(in test: XCTestCase) -> ScreenWorkerService {
        let service = makeService()
        test.addTeardownBlock { try await self.tearDown(service) }
        return service
    }

    func tearDown(_ service: ScreenWorkerService) async throws {
        try await service.shutdown()
        guard FileManager.default.fileExists(atPath: directory.path) else { return }
        if stopsDrivers {
            for file in try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            where file.lastPathComponent.hasPrefix("pid-") {
                let value = try String(contentsOf: file, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
                let pid = try XCTUnwrap(pid_t(value))
                guard pid > 1, pid != getpid() else { throw ScreenDriverError.terminationUnconfirmed }
                guard kill(pid, 0) == -1, errno == ESRCH else { throw ScreenDriverError.terminationUnconfirmed }
            }
        }
        try TestTempDirectory.remove(directory)
    }

    var requestLogs: [URL] {
        let files = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)) ?? []
        return files.filter { $0.lastPathComponent.hasPrefix("requests-") }
    }

    var driverProcessIDs: [pid_t] {
        let files = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)) ?? []
        return files.filter { $0.lastPathComponent.hasPrefix("pid-") }.compactMap { file in
            (try? String(contentsOf: file, encoding: .utf8)).flatMap { pid_t($0.trimmingCharacters(in: .whitespacesAndNewlines)) }
        }
    }

    func calls(in log: URL? = nil) -> [CuaFakeCall] {
        (log.map { [$0] } ?? requestLogs).flatMap { file -> [CuaFakeCall] in
            guard let text = try? String(contentsOf: file, encoding: .utf8) else { return [] }
            return text.split(separator: "\n").compactMap { line in
                guard let request = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any],
                      let parameters = request["params"] as? [String: Any],
                      let tool = parameters["name"] as? String else { return nil }
                return CuaFakeCall(
                    driver: file.lastPathComponent,
                    tool: tool,
                    arguments: parameters["arguments"] as? [String: Any] ?? [:]
                )
            }
        }
    }

    func calls(named tool: String, in log: URL? = nil) -> [CuaFakeCall] {
        calls(in: log).filter { $0.tool == tool }
    }

    func assertDriversStopped(file: StaticString = #filePath, line: UInt = #line) throws {
        for pid in driverProcessIDs {
            XCTAssertEqual(kill(pid, 0), -1, file: file, line: line)
            XCTAssertEqual(errno, ESRCH, file: file, line: line)
        }
    }
}
