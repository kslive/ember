// Stand-ins for App/Sources/LiveContextEngine.swift (the real one drags in the LLM services):
// the same type names, `Phase` cases and published properties LiveOverlay.swift reads.
import Core
import Foundation

struct LiveContextEntry: Identifiable, Equatable {
    let id: UUID
    let at: TimeInterval
    var context: LiveContext
}

@MainActor
final class LiveContextEngine: ObservableObject {
    enum Phase {
        case idle
        case waiting
        case active
        case degraded
    }

    @Published var entries: [LiveContextEntry] = []
    @Published var phase: Phase = .idle

    func stop() {}
}
