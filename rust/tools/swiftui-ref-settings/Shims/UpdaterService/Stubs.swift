// Stub of native/Modules/Services/Updater (surface used by Settings).
import Combine
import Core

@MainActor
public final class UpdaterService: ObservableObject {
    @Published public var phase: UpdaterPhase = .idle
    @Published public var autoUpdate: Bool = true
    public init() {}
    public func update() {}
    public func restart() {}
    public func checkNow() {}
}
