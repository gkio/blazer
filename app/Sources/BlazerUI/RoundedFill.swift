import AppKit

/// A rounded rectangle on a system fill, behind chips, pills, tiles and
/// detail rows. Colors resolve per appearance in `updateLayer`; the corners
/// follow the view's height, so it redraws on resize.
class RoundedFill: NSView {
    /// Corner radius as a fraction of the height, or a fixed radius.
    enum Corners {
        case ratio(CGFloat)
        case fixed(CGFloat)
    }

    var fill: NSColor? = .quaternarySystemFill {
        didSet { needsDisplay = true }
    }

    /// Color and width of an inside border; `nil` draws none.
    var border: (color: NSColor, width: CGFloat)? {
        didSet { needsDisplay = true }
    }

    private let corners: Corners

    init(corners: Corners) {
        self.corners = corners
        super.init(frame: .zero)
        wantsLayer = true
        layerContentsRedrawPolicy = .duringViewResize
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override var wantsUpdateLayer: Bool { true }

    override func updateLayer() {
        guard let layer else { return }
        layer.cornerCurve = .continuous
        layer.cornerRadius = switch corners {
        case let .ratio(ratio): bounds.height * ratio
        case let .fixed(radius): radius
        }
        layer.backgroundColor = fill?.cgColor
        layer.borderWidth = border?.width ?? 0
        layer.borderColor = border?.color.cgColor
    }
}
