import CoreFoundation
import OSLog

/// Latency of UI work up to the frame it produces, as signpost intervals
/// (Instruments ▸ Points of Interest) and debug log lines:
/// `/usr/bin/log stream --level debug --predicate 'category == "timing"'`.
enum FrameTiming {
    static let signposter = OSSignposter(subsystem: Bundle.main.bundleIdentifier ?? "blazer", category: .pointsOfInterest)
    private static let timing = Logger(subsystem: Bundle.main.bundleIdentifier ?? "blazer", category: "timing")

    /// Runs `work` and ends the interval when the run loop next goes idle.
    /// The observer is ordered after Core Animation's commit observer, so
    /// the end marks the frame handed to the render server, not the end of
    /// any animation it started.
    static func measure(_ name: StaticString, _ work: () -> Void) {
        let state = signposter.beginInterval(name)
        let start = ContinuousClock.now
        work()
        let observer = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.beforeWaiting.rawValue, false, CFIndex.max) { _, _ in
            signposter.endInterval(name, state)
            let elapsed = ContinuousClock.now - start
            // Milliseconds with fractions: a whole count of microseconds gets a
            // grouping separator, which is a period in Greek-region formats
            // ("154.369μs" for 154 ms).
            timing.debug("\(name, privacy: .public) \(elapsed.formatted(.units(allowed: [.milliseconds], width: .narrow, fractionalPart: .show(length: 2))), privacy: .public)")
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
    }
}
