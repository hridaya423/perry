import Compression
import Foundation
import zlib

/// Single-disk, non-ZIP64 Open XML packages. Only the XML used by the operation is
/// inflated. Other local records, descriptors and central metadata stay byte-for-byte
/// intact except for their new offsets. No archive path reaches the file system.
struct WorkbookArchive {
    private struct Entry {
        let name: String
        let central: Range<Int>
        let local: Range<Int>
        let payload: Range<Int>
        let expanded: Int
        let method: Int
        let crc: Int
    }

    private static let limit = LocalWorkspaceFiles.maximumWriteBytes
    private static let unsupported = WorkspaceFileError("Use an ordinary .xlsx workbook with unique, unencrypted parts.")
    private let bytes: Data
    private let entries: [String: Entry]
    private let comment: Data
    var names: Set<String> { Set(entries.keys) }

    init(_ bytes: Data) throws {
        guard bytes.startIndex == 0, (22...Self.limit).contains(bytes.count),
              let end = stride(from: bytes.count - 22, through: max(0, bytes.count - 65_557), by: -1).first(where: {
                  bytes[$0] == 0x50 && bytes.u32($0) == 0x06054b50 && $0 + 22 + bytes.u16($0 + 20) == bytes.count
              }), bytes.u32(end + 4) == 0 else { throw Self.unsupported }
        let count = bytes.u16(end + 10), directory = bytes.u32(end + 16)
        guard (1..<4096).contains(count), bytes.u16(end + 8) == count,
              directory + bytes.u32(end + 12) == end else { throw Self.unsupported }

        var cursor = directory, entries: [String: Entry] = [:], unique = Set<String>()
        for _ in 0..<count {
            try ToolContext.requireDispatch()
            guard cursor + 46 <= end, bytes.u32(cursor) == 0x02014b50, bytes.u16(cursor + 34) == 0 else { throw Self.unsupported }
            let size = bytes.u16(cursor + 28), nameStart = cursor + 46
            let next = nameStart + size + bytes.u16(cursor + 30) + bytes.u16(cursor + 32)
            let local = bytes.u32(cursor + 42), flags = bytes.u16(cursor + 8), method = bytes.u16(cursor + 10)
            guard next <= end, local + 30 <= directory, flags & ~0x080e == 0,
                  bytes.u32(local) == 0x04034b50, bytes.u16(local + 6) == flags, bytes.u16(local + 8) == method,
                  bytes.u16(local + 26) == size, size > 0 else { throw Self.unsupported }
            let start = local + 30 + size + bytes.u16(local + 28)
            let stop = start + bytes.u32(cursor + 20)
            let nameBytes = bytes[nameStart..<(nameStart + size)]
            guard stop <= directory, bytes[(local + 30)..<(local + 30 + size)] == nameBytes,
                  let name = String(data: nameBytes, encoding: .utf8), unique.insert(name.lowercased()).inserted,
                  !name.hasPrefix("/"), !name.contains("\\"), !name.split(separator: "/").contains(".."),
                  name.rangeOfCharacter(from: .controlCharacters) == nil else { throw Self.unsupported }
            let descriptor = flags & 8 != 0
            let sizes = descriptor ? stop + (stop + 4 <= directory && bytes.u32(stop) == 0x08074b50 ? 4 : 0) : local + 14
            guard sizes + 12 <= directory, bytes[sizes..<(sizes + 12)] == bytes[(cursor + 16)..<(cursor + 28)] else {
                throw Self.unsupported
            }
            entries[name] = Entry(name: name, central: cursor..<next, local: local..<(descriptor ? sizes + 12 : stop),
                                  payload: start..<stop, expanded: bytes.u32(cursor + 24), method: method, crc: bytes.u32(cursor + 16))
            cursor = next
        }
        guard cursor == end else { throw Self.unsupported }
        var offset = 0
        for entry in entries.values.sorted(by: { $0.local.lowerBound < $1.local.lowerBound }) {
            guard entry.local.lowerBound == offset else { throw Self.unsupported }
            offset = entry.local.upperBound
        }
        guard offset == directory else { throw Self.unsupported }
        self.bytes = bytes
        self.entries = entries
        comment = bytes[(end + 22)...]
    }

    func read(_ name: String) throws -> Data {
        try ToolContext.requireDispatch()
        guard let entry = entries[name], (1...Self.limit).contains(entry.expanded), !entry.payload.isEmpty else { throw Self.unsupported }
        var result: Data
        switch entry.method {
        case 0:
            result = Data(bytes[entry.payload])
        case 8:
            result = Data(count: entry.expanded + 1)
            let count = result.withUnsafeMutableBytes { out in
                bytes[entry.payload].withUnsafeBytes { input in
                    compression_decode_buffer(out.bindMemory(to: UInt8.self).baseAddress!, out.count,
                                              input.bindMemory(to: UInt8.self).baseAddress!, input.count, nil, COMPRESSION_ZLIB)
                }
            }
            guard count == entry.expanded else { throw Self.unsupported }
            result.count = count
        default: throw Self.unsupported
        }
        guard result.count == entry.expanded, result.checksum == entry.crc else { throw Self.unsupported }
        return result
    }

    func replacing(_ changes: [String: Data]) throws -> Data {
        var local = Data(), central = Data()
        for entry in entries.values.sorted(by: { $0.central.lowerBound < $1.central.lowerBound }) where changes[entry.name] == nil {
            try ToolContext.requireDispatch()
            let pointer = entry.central.lowerBound + 42
            central.append(bytes[entry.central.lowerBound..<pointer])
            central.append32(local.count)
            central.append(bytes[(pointer + 4)..<entry.central.upperBound])
            local.append(bytes[entry.local])
        }
        for (name, data) in changes.sorted(by: { $0.key < $1.key }) {
            try ToolContext.requireDispatch()
            guard (1...Self.limit).contains(data.count), name.utf8.count <= 65_535 else { throw Self.unsupported }
            var packed = Data(count: data.count)
            let count = packed.withUnsafeMutableBytes { out in
                data.withUnsafeBytes { input in
                    compression_encode_buffer(out.bindMemory(to: UInt8.self).baseAddress!, out.count,
                                              input.bindMemory(to: UInt8.self).baseAddress!, input.count, nil, COMPRESSION_ZLIB)
                }
            }
            let compressed = count > 0 && count < data.count
            if compressed { packed.count = count } else { packed = data }
            // Shared local and central header, UTF-8 names and a fixed DOS epoch.
            var header = Data([20, 0, 0, 8, compressed ? 8 : 0, 0, 0, 0, 33, 0])
            header.append32(data.checksum)
            header.append32(packed.count)
            header.append32(data.count)
            header.append16(name.utf8.count)
            header.append16(0)
            central.append32(0x02014b50)
            central.append16(20)
            central.append(header)
            central.append(Data(repeating: 0, count: 10))
            central.append32(local.count)
            central.append(contentsOf: name.utf8)
            local.append32(0x04034b50)
            local.append(header)
            local.append(contentsOf: name.utf8)
            local.append(packed)
        }
        let count = names.union(changes.keys).count, offset = local.count
        guard count < 4096, offset + central.count + 22 + comment.count <= Self.limit else { throw Self.unsupported }
        local.append(central)
        local.append32(0x06054b50)
        local.append32(0)
        local.append16(count)
        local.append16(count)
        local.append32(central.count)
        local.append32(offset)
        local.append16(comment.count)
        local.append(comment)
        return local
    }
}

private extension Data {
    func u16(_ i: Int) -> Int { Int(self[i]) | Int(self[i + 1]) << 8 }
    func u32(_ i: Int) -> Int { u16(i) | u16(i + 2) << 16 }
    mutating func append16(_ n: Int) {
        append(UInt8(truncatingIfNeeded: n))
        append(UInt8(truncatingIfNeeded: n >> 8))
    }
    mutating func append32(_ n: Int) {
        append16(n)
        append16(n >> 16)
    }
    var checksum: Int {
        withUnsafeBytes { Int(crc32(0, $0.bindMemory(to: UInt8.self).baseAddress, UInt32($0.count))) }
    }
}
