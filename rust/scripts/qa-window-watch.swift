// Screen guard for live QA (scripts/live-qa.sh): polls the window server every 20 ms while the
// app under test runs. The first window of that process a user could see — on screen, alpha > 0,
// intersecting a display — is recorded as a failed `screen-guard` line of results.jsonl and the
// app is killed at once (SIGKILL: nothing may stay on the user's screen to be clicked); live-qa.sh
// then aborts the run.
//
//   qa-window-watch <pid> <results.jsonl> <scenario>
import CoreGraphics
import Foundation

let args = CommandLine.arguments
guard args.count == 4, let pid = Int32(args[1]) else {
    FileHandle.standardError.write("usage: qa-window-watch <pid> <results.jsonl> <scenario>\n".data(using: .utf8)!)
    exit(2)
}
let results = args[2], scenario = args[3]

/// Online (not only active) displays: an asleep display still shows the window once it wakes.
func displays() -> [CGRect] {
    var n: UInt32 = 0
    CGGetOnlineDisplayList(0, nil, &n)
    var ids = [CGDirectDisplayID](repeating: 0, count: Int(n))
    CGGetOnlineDisplayList(n, &ids, &n)
    return ids.map { CGDisplayBounds($0) }
}

func append(_ obj: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: obj), let h = FileHandle(forWritingAtPath: results) else { return }
    h.seekToEndOfFile()
    h.write(data)
    h.write("\n".data(using: .utf8)!)
    h.closeFile()
}

while kill(pid, 0) == 0 {
    let screens = displays()
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
    for w in list where (w[kCGWindowOwnerPID as String] as? Int32) == pid {
        let num = w[kCGWindowNumber as String] as? Int ?? 0
        let alpha = w[kCGWindowAlpha as String] as? Double ?? 1
        guard alpha > 0.01,
              let b = w[kCGWindowBounds as String] as? NSDictionary,
              let r = CGRect(dictionaryRepresentation: b as CFDictionary),
              r.width > 1, r.height > 1,
              screens.contains(where: { $0.intersects(r) }) else { continue }
        kill(pid, SIGKILL)
        let layer = w[kCGWindowLayer as String] as? Int ?? 0
        let name = w[kCGWindowName as String] as? String ?? ""
        append([
            "t": Date().timeIntervalSince1970, "scenario": scenario, "i": -2, "step": "screen-guard", "ok": false, "ms": 0,
            "detail": String(format: "window %d visible on screen: layer %d, alpha %.2f, frame (%.0f, %.0f %.0f×%.0f) %@ — app killed",
                             num, layer, alpha, r.minX, r.minY, r.width, r.height, name),
        ])
        exit(1)
    }
    usleep(20_000)
}
