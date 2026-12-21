import Foundation
import PerryBrain

let supportDir = FileManager.default.homeDirectoryForCurrentUser
    .appendingPathComponent("Library/Application Support/Perry", isDirectory: true)
let socketPath = ProcessInfo.processInfo.environment["PERRY_MCP_SOCKET"]
    ?? supportDir.appendingPathComponent("perry-mcp.sock").path

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("perry-mcp: \(message)\n".utf8))
    exit(2)
}

let token = ProcessInfo.processInfo.environment["PERRY_MCP_TOKEN"]
    ?? (try? String(contentsOf: supportDir.appendingPathComponent(SocketAuth.tokenFileName),
                    encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines)
guard let token, !token.isEmpty else {
    fail("no auth token — Perry's MCP socket needs Perry running once to mint it")
}

let fd = socket(AF_UNIX, SOCK_STREAM, 0)
guard fd >= 0 else { fail("socket() failed: \(errno)") }

var addr = sockaddr_un()
addr.sun_family = sa_family_t(AF_UNIX)
let pathBytes = Array(socketPath.utf8CString)
guard pathBytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else {
    fail("socket path too long")
}
_ = withUnsafeMutablePointer(to: &addr.sun_path.0) { dest in
    pathBytes.withUnsafeBufferPointer { src in
        memcpy(dest, src.baseAddress, src.count)
    }
}
let connected = withUnsafePointer(to: &addr) { ptr in
    ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
        connect(fd, sa, socklen_t(MemoryLayout<sockaddr_un>.size))
    }
}
guard connected == 0 else { fail("connect failed — is Perry running? (\(errno))") }

func socketWrite(_ fd: Int32, _ string: String) {
    var bytes = Array(string.utf8)
    bytes.withUnsafeBufferPointer { ptr in
        var sent = 0
        while sent < bytes.count {
            let n = send(fd, ptr.baseAddress! + sent, bytes.count - sent, 0)
            if n <= 0 { return }
            sent += n
        }
    }
}

let debug = ProcessInfo.processInfo.environment["PERRY_MCP_DEBUG"] != nil
func trace(_ message: String) {
    if debug { FileHandle.standardError.write(Data("perry-mcp: \(message)\n".utf8)) }
}

socketWrite(fd, "{\"token\":\"\(token)\"}\n")
trace("sent hello, fd=\(fd)")

let pump = Thread {
    var pending = Data()
    var buffer = [UInt8](repeating: 0, count: 8192)
    while true {
        let n = recv(fd, &buffer, buffer.count, 0)
        if n <= 0 { break }
        if debug { FileHandle.standardError.write(Data("perry-mcp: ← \(n) bytes\n".utf8)) }
        guard let newline = buffer[..<n].lastIndex(of: 0x0a) else {
            pending.append(contentsOf: buffer[..<n])
            continue
        }
        if !pending.isEmpty {
            pending.withUnsafeBytes { bytes in
                _ = fwrite(bytes.baseAddress, 1, bytes.count, stdout)
            }
            pending.removeAll(keepingCapacity: true)
        }
        _ = fwrite(buffer, 1, newline + 1, stdout)
        pending.append(contentsOf: buffer[(newline + 1)..<n])
        fflush(stdout)
    }
    exit(0)
}
pump.start()

while let line = readLine() {
    trace("→ \(line.prefix(120))")
    socketWrite(fd, line + "\n")
}
trace("stdin closed")
exit(0)
