import Foundation
import Testing

@testable import TerminalRendering

/// The frame loop: a surface draws once per change, then goes idle. Tests have no window,
/// so no display link; they draw as its callback would.
@MainActor
struct SurfaceRendererTests {
    let harness: RenderHarness
    let renderer: SurfaceRenderer

    init() throws {
        harness = try RenderHarness()
        renderer = try SurfaceRenderer(
            device: harness.device, shaderLibrary: harness.library, font: RenderHarness.font
        )
        renderer.resize(to: CGSize(width: 240, height: 120), scale: 2)
    }

    @Test func drawsNothingBeforeThereIsContent() {
        renderer.scrollOffset = 10
        #expect(renderer.isIdle)
    }

    @Test func drawsOnceForNewContentThenGoesIdle() {
        renderer.show(FrameRendererTests.styledText)
        #expect(!renderer.isIdle)

        renderer.drawIfNeeded()
        #expect(renderer.isIdle)
    }

    @Test func drawsWhenTheScrollOffsetChanges() {
        renderer.show(FrameRendererTests.styledText)
        renderer.drawIfNeeded()

        renderer.scrollOffset = 0
        let idleForSameOffset = renderer.isIdle
        renderer.scrollOffset = 3.5
        let idleForNewOffset = renderer.isIdle
        renderer.drawIfNeeded()

        #expect(idleForSameOffset)
        #expect(!idleForNewOffset)
        #expect(renderer.isIdle)
    }

    @Test func fitsWholeCellsAndPlacesThemInPoints() {
        let cell = harness.pixelSize(of: GridSize(rows: 1, columns: 1), scale: 2)
        let size = CGSize(
            width: (Double(cell.width) * 7 + 1) / 2, height: (Double(cell.height) * 3 + 1) / 2)
        #expect(renderer.gridSize(fitting: size) == GridSize(rows: 3, columns: 7))
        #expect(renderer.gridSize(fitting: .zero) == GridSize(rows: 1, columns: 1))
        #expect(
            renderer.frame(ofRow: 2, column: 3)
                == CGRect(
                    x: Double(cell.width) * 3 / 2, y: Double(cell.height) * 2 / 2,
                    width: Double(cell.width) / 2, height: Double(cell.height) / 2))
    }
}
