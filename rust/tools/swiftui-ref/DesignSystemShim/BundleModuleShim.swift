import Foundation
extension Foundation.Bundle {
    static let module: Bundle = {
        if let dir = ProcessInfo.processInfo.environment["EMBER_FONTS"] { return Bundle(path: dir) ?? .main }
        return .main
    }()
}
