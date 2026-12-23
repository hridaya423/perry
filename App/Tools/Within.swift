import Foundation

/// Nil if the work, which must have no side effects, isn't done in time. It is not waited for, because reading text
/// from a picture can't be interrupted and takes over a minute the first time.
func within<Value: Sendable>(_ limit: Duration, _ work: @escaping @Sendable () async -> Value?) async -> Value? {
    let (results, first) = AsyncStream<Value?>.makeStream(bufferingPolicy: .bufferingOldest(1))
    let working = Task { first.yield(await work()); first.finish() }
    let timer = Task { try await Task.sleep(for: limit); first.yield(nil); first.finish() }
    defer { working.cancel(); timer.cancel() }
    for await result in results { return result }
    return nil
}
