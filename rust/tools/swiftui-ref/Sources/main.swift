// SwiftUI ground truth for ember-ui, rendered OFFSCREEN with ImageRenderer (no NSApplication run loop,
// no windows). Build: ./build.sh (Command Line Tools only).
import Foundation

@main
struct SwiftUIRef {
    @MainActor static func main() {
        let args = CommandLine.arguments
        let usage = "usage: swiftui-ref render <outdir> [case-name-filter] | swiftui-ref probe <out.json>"
        guard args.count >= 3 else {
            FileHandle.standardError.write(Data((usage + "\n").utf8))
            exit(2)
        }
        EmberFonts.register()
        do {
            switch args[1] {
            case "render": try runRender(outdir: args[2], filter: args.count > 3 ? args[3] : nil)
            case "probe": try runProbe(out: args[2])
            default:
                FileHandle.standardError.write(Data((usage + "\n").utf8))
                exit(2)
            }
        } catch {
            FileHandle.standardError.write(Data("error: \(error)\n".utf8))
            exit(1)
        }
    }
}
