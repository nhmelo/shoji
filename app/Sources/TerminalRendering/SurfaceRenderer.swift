import AppKit
import CoreText
import Metal
import QuartzCore

/// Draws one pane's screen into a `CAMetalLayer`, in step with the display.
///
/// Give it snapshots with ``show(_:)`` and the scroll position with ``scrollOffset``. It
/// draws at the next display refresh after something changed, and not at all while
/// nothing does: an idle surface wakes no thread. The host view embeds ``layer``, calls
/// ``drawInStep(with:)`` once, and calls ``resize(to:scale:)`` when its size or backing
/// scale changes.
///
/// Frames are built and encoded on the main thread, where the view's display link calls
/// back, into drawables taken from the layer. (A `CAMetalDisplayLink`, which hands out
/// its own drawables, stalled for up to a second after a few frames in a real window.)
@MainActor
public final class SurfaceRenderer {
    /// The layer frames are drawn into. Its size and scale are set by ``resize(to:scale:)``.
    public let layer: CAMetalLayer

    /// How far the content is scrolled up, in points.
    ///
    /// At 0, the snapshot's first row is at the top of the layer. A snapshot may hold more
    /// rows than the layer shows, so that scrolling within them needs no new snapshot;
    /// rows outside the layer aren't seen. Fractions of a point are kept, so scrolling moves continuously; each frame rounds
    /// the offset to whole device pixels to keep text sharp.
    public var scrollOffset: Double = 0 {
        didSet {
            if scrollOffset != oldValue {
                setNeedsDraw()
            }
        }
    }

    /// Called on the main thread after each frame is handed to the GPU to present.
    public var frameDrawn: (() -> Void)?

    private let frameRenderer: FrameRenderer
    /// Calls back at each refresh of the display the host view is on, while not paused.
    private var displayLink: CADisplayLink?
    private let displayLinkTarget = DisplayLinkTarget()
    private var hasContent = false
    /// Whether something changed since the last frame drawn.
    private var needsDraw = false

    /// Creates a renderer whose layer shows nothing until the first ``show(_:)``.
    ///
    /// - Parameters:
    ///   - device: The GPU to draw with.
    ///   - shaderLibrary: The app's shader library, `default.metallib` in the bundle's
    ///     resources.
    ///   - font: The font to draw text in, at its point size.
    /// - Throws: If the shaders can't be built into pipelines for `device`.
    public init(device: any MTLDevice, shaderLibrary: any MTLLibrary, font: CTFont) throws {
        layer = CAMetalLayer()
        layer.device = device
        layer.pixelFormat = FrameRenderer.pixelFormat
        layer.colorspace = CGColorSpace(name: CGColorSpace.sRGB)
        layer.isOpaque = true
        layer.framebufferOnly = true
        frameRenderer = try FrameRenderer(
            device: device, shaderLibrary: shaderLibrary, font: font, scale: layer.contentsScale
        )
        displayLinkTarget.renderer = self
    }

    isolated deinit {
        displayLink?.invalidate()
    }

    /// Draws in step with the display `view` is on, following it from display to display.
    /// Call it once, with the view whose backing layer is ``layer``; until then nothing is
    /// drawn.
    public func drawInStep(with view: NSView) {
        precondition(displayLink == nil, "the renderer already draws in step with a view")
        let link = view.displayLink(
            target: displayLinkTarget, selector: #selector(DisplayLinkTarget.step(_:)))
        link.isPaused = !needsDraw
        link.add(to: .main, forMode: .common)
        displayLink = link
    }

    /// Draws `snapshot` from the next display refresh on, replacing what was shown.
    public func show(_ snapshot: ScreenSnapshot) {
        frameRenderer.show(snapshot)
        hasContent = true
        setNeedsDraw()
    }

    /// Sets the layer's size and backing scale, redrawing every glyph if the scale changed.
    ///
    /// - Parameters:
    ///   - size: The size in points.
    ///   - scale: The number of device pixels per point (2 on a Retina display).
    public func resize(to size: CGSize, scale: Double) {
        layer.contentsScale = scale
        layer.drawableSize = CGSize(width: size.width * scale, height: size.height * scale)
        frameRenderer.setScale(scale)
        setNeedsDraw()
    }

    /// The grid of whole cells that fits in `size` points, at least one row and column.
    public func gridSize(fitting size: CGSize) -> GridSize {
        let font = frameRenderer.font
        let scale = frameRenderer.scale
        return GridSize(
            rows: max(1, Int(size.height * scale) / font.cellHeight),
            columns: max(1, Int(size.width * scale) / font.cellWidth))
    }

    /// The height of a row of cells, in points.
    public var rowHeight: Double {
        Double(frameRenderer.font.cellHeight) / frameRenderer.scale
    }

    /// Where the cell at `row` and `column` is drawn, in points from the top left of the
    /// layer when the content isn't scrolled.
    public func frame(ofRow row: Int, column: Int) -> CGRect {
        let font = frameRenderer.font
        let scale = frameRenderer.scale
        let width = Double(font.cellWidth) / scale
        let height = Double(font.cellHeight) / scale
        return CGRect(
            x: Double(column) * width, y: Double(row) * height, width: width, height: height)
    }

    /// Whether there's nothing new to draw, so the display link is paused.
    var isIdle: Bool { !needsDraw }

    private func setNeedsDraw() {
        guard hasContent else { return }
        needsDraw = true
        displayLink?.isPaused = false
    }

    /// Draws a frame if something changed, then pauses the display link until something
    /// changes again. If the GPU or the display is behind, the link keeps running and the
    /// frame is tried again at the next refresh.
    func drawIfNeeded() {
        guard needsDraw else { return }
        // Waits for a drawable only while all of them are on screen or queued for it, which
        // at one frame per refresh is rare and short (`allowsNextDrawableTimeout` caps it).
        guard let drawable = layer.nextDrawable() else {
            renderSignposter.emitEvent("No drawable")
            return
        }
        guard
            let commandBuffer = frameRenderer.encodeFrame(
                scrollOffset: scrollOffset, into: drawable.texture
            )
        else {
            renderSignposter.emitEvent("GPU behind")
            return
        }
        let interval = renderSignposter.beginInterval("Present")
        commandBuffer.present(drawable)
        commandBuffer.commit()
        renderSignposter.endInterval("Present", interval)
        needsDraw = false
        displayLink?.isPaused = true
        frameDrawn?()
    }
}

/// Receives the display link's callbacks for a ``SurfaceRenderer``, which keeps `NSObject`
/// and the Objective-C callback out of the renderer's public interface.
@MainActor
private final class DisplayLinkTarget: NSObject {
    /// The renderer to draw. Weak, because the renderer owns this target.
    weak var renderer: SurfaceRenderer?
}

extension DisplayLinkTarget {
    /// The display link's callback, at each refresh while it runs. The link was added to
    /// the main run loop, so this is on the main thread.
    @objc func step(_ link: CADisplayLink) {
        renderer?.drawIfNeeded()
    }
}
