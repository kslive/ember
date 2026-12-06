import Core
import Darwin
import Foundation

/// One event from the recognizer. An empty partial clears the last provisional line.
public struct TinyASRLiveUpdate: Sendable {
    public let committed: [TranscriptSegment]
    public let partial: TranscriptSegment?
}

/// A model session for one capture channel. Frames and replies are serialized on a
/// worker queue so waiting for the local recognizer never blocks the recording UI.
public final class TinyASRLiveStream: @unchecked Sendable {
    public static let maxSamplesPerPush = 5120
    private let process = Process()
    private let input: FileHandle
    private let output: FileHandle
    private let meetingId: String
    private let queue = DispatchQueue(label: "com.kslff.ember.tinyasr.live", qos: .userInitiated)
    private let lock = NSLock()
    private var stopped = false
    private var fedSamples = 0
    private var pending = Data()

    init(executable: URL, arguments: [String], meetingId: String) throws {
        self.meetingId = meetingId
        let stdin = Pipe()
        let stdout = Pipe()
        input = stdin.fileHandleForWriting
        output = stdout.fileHandleForReading
        guard fcntl(input.fileDescriptor, F_SETNOSIGPIPE, 1) != -1 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        process.executableURL = executable
        process.arguments = arguments
        process.standardInput = stdin
        process.standardOutput = stdout
        process.standardError = FileHandle.nullDevice
        try process.run()
        try? stdin.fileHandleForReading.close()
        try? stdout.fileHandleForWriting.close()
    }

    /// Sends one short block and returns its provisional and confirmed text events.
    public func push(_ samples: [Float]) async throws -> [TinyASRLiveUpdate] {
        guard !samples.isEmpty else { return [] }
        guard samples.count <= Self.maxSamplesPerPush else { throw CocoaError(.fileWriteUnknown) }
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                queue.async {
                    continuation.resume(with: Result { try self.exchange(samples) })
                }
            }
        } onCancel: { self.stop() }
    }

    public func stop() {
        let once = lock.withLock {
            let wasStopped = stopped
            stopped = true
            return !wasStopped
        }
        if once, process.isRunning { process.terminate() }
    }

    deinit { stop() }

    static func pcmFrame(_ samples: [Float]) -> Data {
        var count = UInt32(samples.count).littleEndian
        var frame = Data(capacity: 4 + 2 * samples.count)
        withUnsafeBytes(of: &count) { frame.append(contentsOf: $0) }
        let pcm = samples.map { sample -> Int16 in
            let clamped = sample.isFinite ? min(max(sample, -1), 1) : 0
            return Int16((clamped * 32767).rounded()).littleEndian
        }
        pcm.withUnsafeBytes { frame.append(contentsOf: $0) }
        return frame
    }

    private func exchange(_ samples: [Float]) throws -> [TinyASRLiveUpdate] {
        guard !lock.withLock({ stopped }) else { throw CancellationError() }
        try input.write(contentsOf: Self.pcmFrame(samples))
        fedSamples += samples.count
        let reply = try readReply()
        return try TinyASR.liveUpdates(from: reply, meetingId: meetingId, duration: Double(fedSamples) / 16000)
    }

    private func readReply() throws -> Data {
        let deadline = ContinuousClock.now.advanced(by: .seconds(8))
        while true {
            if let end = pending.firstIndex(of: 0x0A) {
                let line = Data(pending[..<end])
                pending.removeSubrange(...end)
                return line
            }
            guard !lock.withLock({ stopped }) else { throw CancellationError() }
            guard pending.count < 1_048_576 else { throw CocoaError(.fileReadCorruptFile) }
            guard ContinuousClock.now < deadline else { throw POSIXError(.ETIMEDOUT) }
            var descriptor = pollfd(fd: output.fileDescriptor, events: Int16(POLLIN), revents: 0)
            let ready = poll(&descriptor, 1, 150)
            if ready == 0 || (ready < 0 && errno == EINTR) { continue }
            if ready < 0 { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
            // FileHandle may wait for its full requested count. A single POSIX
            // read returns the available bytes while the helper keeps stdout open.
            var bytes = [UInt8](repeating: 0, count: 8192)
            let count = bytes.withUnsafeMutableBytes {
                Darwin.read(output.fileDescriptor, $0.baseAddress, $0.count)
            }
            if count < 0 && errno == EINTR { continue }
            if count < 0 { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
            guard count > 0 else {
                if lock.withLock({ stopped }) { throw CancellationError() }
                throw POSIXError(.EPIPE)
            }
            pending.append(contentsOf: bytes.prefix(count))
        }
    }
}
