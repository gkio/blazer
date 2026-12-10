// Floating "Pill bars" indicator (option A), docked near the right screen edge. Display only:
// options live in the menu bar icon, so the window ignores the mouse and never needs to resize.
//   idle:       tiny dark capsule with 3 dots
//   talking:    7 white bars following the live mic level
//   handsFree:  same, wider, with a red dot: recording continues without holding the key
//   generating: a wave runs through the bars
//   error:      red flash, then back to idle
//
// Performance (measured with the bench): resizing the window on state changes and re-committing
// layers every frame blocked the main thread 150–450 ms. Now the window has one fixed size, all
// motion is Core Animation (interpolated by the render server), and talking commits only once per
// audio chunk (~12/s) with a short implicit animation in between.
import AppKit
import QuartzCore

/// Never becomes key or main, so it can never steal focus from the app you dictate into.
final class IndicatorPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

final class Indicator {
    enum State { case idle, talking, handsFree, generating, error }
    private(set) var state: State = .idle

    private let panel = IndicatorPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    private let root = CALayer()
    private let pill = CALayer()
    private var bars: [CALayer] = []
    private var dots: [CALayer] = []
    private let lockDot = CALayer()
    private var generation = 0          // invalidates delayed work from an older state
    private var screen: NSScreen? = NSScreen.main
    private var smoothed: Float = 0
    private var tick = 0.0

    // Geometry (points)
    private let edgeMargin: CGFloat = 12
    private let barCount = 7, barW: CGFloat = 3, barGap: CGFloat = 3, barMinH: CGFloat = 3, barMaxH: CGFloat = 20
    private lazy var activeSize = CGSize(width: CGFloat(barCount) * barW + CGFloat(barCount - 1) * barGap + 26, height: 34)
    private lazy var handsFreeSize = CGSize(width: activeSize.width + 14, height: activeSize.height)
    private let idleSize = CGSize(width: 34, height: 12)
    private let weights: [Float] = [0.5, 0.72, 0.9, 1, 0.9, 0.72, 0.5]
    private let phases: [Double] = [0, 1.7, 0.6, 2.4, 1.1, 2.9, 0.3]
    private let pillColor = NSColor(white: 0.07, alpha: 0.96).cgColor
    private let ease = CAMediaTimingFunction(controlPoints: 0.2, 0.9, 0.25, 1)
    // Cached: the system query is an XPC round trip, too slow to make on every animation.
    private var reduceMotion = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion

    init() {
        let view = NSView()
        view.layer = root          // layer-hosting: AppKit never redraws it, we own the layer tree
        view.wantsLayer = true
        root.addSublayer(pill)
        pill.backgroundColor = pillColor
        pill.borderColor = NSColor(white: 1, alpha: 0.14).cgColor
        pill.borderWidth = 0.5
        pill.cornerCurve = .continuous
        for _ in 0..<barCount {
            let b = CALayer()
            b.backgroundColor = .white
            b.cornerRadius = barW / 2
            b.bounds = CGRect(x: 0, y: 0, width: barW, height: barMinH)
            pill.addSublayer(b)
            bars.append(b)
        }
        lockDot.backgroundColor = NSColor.systemRed.cgColor
        lockDot.cornerRadius = 3
        lockDot.opacity = 0
        pill.addSublayer(lockDot)
        for _ in 0..<3 {
            let d = CALayer()
            d.backgroundColor = NSColor(white: 0.6, alpha: 1).cgColor
            d.cornerRadius = 1.5
            pill.addSublayer(d)
            dots.append(d)
        }

        panel.contentView = view
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        panel.animationBehavior = .none

        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil, queue: .main) { [weak self] _ in
            self?.reduceMotion = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        }
        NotificationCenter.default.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main) { [weak self] _ in
            self?.placePanel()
        }

        placePanel()
        layout(idleSize, active: false, animated: false)
        panel.orderFrontRegardless()
    }

    // MARK: State

    func set(_ s: State) {
        state = s
        generation += 1
        let gen = generation
        stopWave()
        pill.backgroundColor = s == .error ? NSColor.systemRed.cgColor : pillColor
        switch s {
        case .talking:
            smoothed = 0
            setBarHeights(animated: false) { _ in self.barMinH }
            animate(0.34) { self.layout(self.activeSize, active: true) }
        case .handsFree:   // continues from talking: bars keep following the voice
            animate(0.3) { self.layout(self.handsFreeSize, active: true, locked: true) }
        case .generating:
            animate(0.34) { self.layout(self.activeSize, active: true) }
            startWave()
        case .error:
            animate(0.34) { self.layout(self.activeSize, active: true) }
            setBarHeights(animated: false) { _ in self.barMinH }
            DispatchQueue.main.asyncAfter(deadline: .now() + 2.5) { [weak self] in
                if self?.generation == gen { self?.set(.idle) }
            }
        case .idle:
            animate(0.32) { self.layout(self.idleSize, active: false) }
        }
    }

    /// Mic level 0...1 for the latest audio chunk (~12/s). Core Animation interpolates between pushes.
    func push(level: Float) {
        guard state == .talking || state == .handsFree else { return }
        smoothed += (level - smoothed) * (level > smoothed ? 0.7 : 0.35)   // fast attack, slower release
        tick += 1
        let t = tick
        setBarHeights(animated: true) { i in
            let wobble = 0.7 + 0.3 * Float(sin(t * 1.9 + self.phases[i]))
            let v = min(1, self.smoothed * self.weights[i] * wobble * 1.3)
            return self.barMinH + (self.barMaxH - self.barMinH) * CGFloat(v)
        }
    }

    /// Show on the screen you're working on (the one with the mouse). Moves the window only if the screen changed.
    func followMouseScreen() {
        let m = NSEvent.mouseLocation
        let s = NSScreen.screens.first { NSMouseInRect(m, $0.frame, false) } ?? NSScreen.main
        guard s != screen else { return }
        screen = s
        placePanel()
    }

    // MARK: Layout

    /// One fixed window size for every state, anchored right-center of the visible frame (respects Dock/menu bar).
    private func placePanel() {
        guard let vf = (screen ?? NSScreen.main)?.visibleFrame else { return }
        let size = handsFreeSize   // largest state; the window never resizes after this
        panel.setFrame(NSRect(x: vf.maxX - edgeMargin - size.width, y: vf.midY - size.height / 2, width: size.width, height: size.height), display: false)
        root.frame = CGRect(origin: .zero, size: size)
    }

    /// Pill right-aligned and vertically centered in the window; bars and dots centered in the pill.
    private func layout(_ size: CGSize, active: Bool, locked: Bool = false, animated: Bool = true) {
        CATransaction.begin()
        if !animated { CATransaction.setDisableActions(true) }
        let w = handsFreeSize
        pill.frame = CGRect(x: w.width - size.width, y: (w.height - size.height) / 2, width: size.width, height: size.height)
        pill.cornerRadius = size.height / 2
        let total = CGFloat(barCount) * barW + CGFloat(barCount - 1) * barGap
        let shift: CGFloat = locked ? 7 : 0          // room for the red dot on the left
        lockDot.frame = CGRect(x: 11, y: size.height / 2 - 3, width: 6, height: 6)
        lockDot.opacity = locked ? 1 : 0
        for (i, bar) in bars.enumerated() {
            bar.position = CGPoint(x: (size.width - total) / 2 + shift + CGFloat(i) * (barW + barGap) + barW / 2, y: size.height / 2)
            bar.opacity = active ? 1 : 0
        }
        let dotsW: CGFloat = 3 * 3 + 2 * 4
        for (i, d) in dots.enumerated() {
            d.frame = CGRect(x: (size.width - dotsW) / 2 + CGFloat(i) * 7, y: size.height / 2 - 1.5, width: 3, height: 3)
            d.opacity = active ? 0 : 1
        }
        CATransaction.commit()
    }

    private func animate(_ duration: CFTimeInterval, _ body: () -> Void) {
        CATransaction.begin()
        CATransaction.setAnimationDuration(reduceMotion ? 0 : duration)
        CATransaction.setAnimationTimingFunction(ease)
        body()
        CATransaction.commit()
    }

    private func setBarHeights(animated: Bool, _ h: (Int) -> CGFloat) {
        CATransaction.begin()
        if animated {
            CATransaction.setAnimationDuration(0.09)   // ≈ one audio chunk: render server fills the frames between
            CATransaction.setAnimationTimingFunction(CAMediaTimingFunction(name: .linear))
        } else {
            CATransaction.setDisableActions(true)
        }
        for (i, b) in bars.enumerated() { b.bounds.size.height = h(i) }
        CATransaction.commit()
    }

    // MARK: Generating: wave through the bars (runs entirely in the render server)

    private func startWave() {
        setBarHeights(animated: false) { _ in self.barMaxH * 0.75 }
        let now = CACurrentMediaTime()
        for (i, b) in bars.enumerated() {
            let scale = CABasicAnimation(keyPath: "transform.scale.y")
            scale.fromValue = reduceMotion ? 0.75 : 0.25
            scale.toValue = 1
            let fade = CABasicAnimation(keyPath: "opacity")
            fade.fromValue = 0.4
            fade.toValue = 1
            let g = CAAnimationGroup()
            g.animations = [scale, fade]
            g.duration = 0.5
            g.autoreverses = true
            g.repeatCount = .infinity
            g.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            g.beginTime = now + Double(i) * 0.08
            g.fillMode = .backwards
            b.add(g, forKey: "wave")
        }
    }

    private func stopWave() { bars.forEach { $0.removeAnimation(forKey: "wave") } }
}
