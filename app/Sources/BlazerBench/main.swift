import BlazerCore
import Foundation

/// End-to-end query latency as the shell sees it: Swift → FFI → engine →
/// records lifted back into Swift. Usage: blazer-bench [iterations] [query...]
let arguments = CommandLine.arguments.dropFirst()
let iterations = arguments.first.flatMap(Int.init) ?? 2_000
let queries = arguments.count > 1 ? Array(arguments.dropFirst()) : ["a", "ar", "saf", "system settings", "xyz", "1+2", "5 km to miles"]

let data = FileManager.default.temporaryDirectory.appending(path: "blazer-bench-\(ProcessInfo.processInfo.processIdentifier)")
try FileManager.default.createDirectory(at: data, withIntermediateDirectories: true)
defer { try? FileManager.default.removeItem(at: data) }

/// Rows a launcher window shows at once.
let visibleRows: UInt32 = 8
let clock = ContinuousClock()
var engine: Engine?
let startup = try clock.measure { engine = try Engine(configPath: ProcessInfo.processInfo.environment["BLAZER_CONFIG"] ?? "/nonexistent/config.toml", dataDir: data.path) }
guard let engine else { exit(1) }
print("engine startup: \(startup)")
print("query".padding(toLength: 18, withPad: " ", startingAt: 0), "items", "    p50", "    p90", "    p99")

for query in queries {
    for _ in 0..<100 { _ = engine.query(text: query) } // warm-up
    var samples: [Duration] = []
    samples.reserveCapacity(iterations)
    var items = 0
    for _ in 0..<iterations {
        // What the UI does per keystroke: query, then lift the visible rows.
        samples.append(clock.measure {
            let results = engine.query(text: query)
            items = Int(results.count())
            for index in 0..<min(results.count(), visibleRows) { _ = results.item(index: index) }
        })
    }
    samples.sort()
    func percentile(_ p: Double) -> String {
        let micros = Double(samples[Int(Double(samples.count - 1) * p)].components.attoseconds) / 1e12
        return String(format: "%6.1fµs", micros)
    }
    print(query.padding(toLength: 18, withPad: " ", startingAt: 0), String(format: "%5d", items), percentile(0.5), percentile(0.9), percentile(0.99))
}

// Snippets: one keyboard event through the FFI, as the event tap sends it.
let prose = Array("the quick brown fox jumps over the lazy dog ").map(String.init)
var keySamples: [Duration] = []
keySamples.reserveCapacity(iterations * 10)
for i in 0..<(iterations * 10) {
    let chars = prose[i % prose.count]
    keySamples.append(clock.measure { _ = engine.snippetKey(chars: chars, keyCode: 0, command: false, secureInput: false) })
}
keySamples.sort()
func nanoseconds(_ samples: [Duration], _ p: Double) -> String {
    let nanos = Double(samples[Int(Double(samples.count - 1) * p)].components.attoseconds) / 1e9
    return String(format: "%6.0fns", nanos)
}
print("snippet keystroke", "     ", nanoseconds(keySamples, 0.5), nanoseconds(keySamples, 0.9), nanoseconds(keySamples, 0.99))
