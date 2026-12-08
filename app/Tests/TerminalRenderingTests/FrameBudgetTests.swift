import Metal
import Testing

@testable import TerminalRendering

/// A full-screen frame against the frame budget in docs/architecture/performance-budgets.md.
///
/// The screen is a 5K display at 2×: 320 × 90 cells of 8 × 16 points, every cell holding
/// a glyph and every fourth cell a background of its own, which is more than any real
/// screen draws. `cargo xtask test` runs a debug build, whose CPU times are many times a
/// release build's, so only the GPU time and the scroll-only CPU time are checked here.
/// Release numbers are recorded in docs/swift/rendering-metal.md.
struct FrameBudgetTests {
    static let frameBudget = Duration.microseconds(8_333)

    let harness: RenderHarness

    init() throws {
        harness = try RenderHarness()
    }

    /// Snapshots of the same full screen of text, shifted by `variant` characters, so
    /// each one is new content made of glyphs already in the atlas.
    static func fullScreen(variant: Int) -> ScreenSnapshot {
        let size = GridSize(rows: 90, columns: 320)
        let printable = Array(
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789{}[]()<>")
        let palette = [
            RGBColor(red: 0xEE, green: 0xEE, blue: 0xEE),
            RGBColor(red: 0xE0, green: 0x40, blue: 0x40),
            RGBColor(red: 0x40, green: 0xC0, blue: 0x60),
            RGBColor(red: 0x30, green: 0x60, blue: 0xD0),
        ]
        let background = RGBColor(red: 0x1C, green: 0x1C, blue: 0x1C)
        var cells: [Cell] = []
        cells.reserveCapacity(size.rows * size.columns)
        for row in 0..<size.rows {
            for column in 0..<size.columns {
                let index = row * 7 + column + variant
                cells.append(
                    Cell(
                        printable[index % printable.count],
                        foreground: palette[index % palette.count],
                        background: index % 4 == 0
                            ? palette[(index / 4) % palette.count] : background,
                        style: index % 9 == 0 ? .bold : []
                    )
                )
            }
        }
        let cursor = Cursor(row: 45, column: 160, shape: .block, color: palette[0])
        return ScreenSnapshot(size: size, background: background, cells: cells, cursor: cursor)
    }

    @Test func aFullScreenFrameFitsTheBudget() async throws {
        let scale = 2.0
        let renderer = try harness.makeRenderer(scale: scale)
        let snapshots = (0..<4).map(Self.fullScreen(variant:))
        let (width, height) = harness.pixelSize(of: snapshots[0].size, scale: scale)
        let target = harness.makeTarget(width: width, height: height)

        // The first frame rasterizes every glyph; it's measured separately.
        renderer.show(snapshots[0])
        let firstFrame = try await measureFrame(renderer, target: target)

        var rebuilds: [FrameTiming] = []
        var scrolls: [FrameTiming] = []
        for frame in 0..<40 {
            renderer.show(snapshots[frame % snapshots.count])
            rebuilds.append(try await measureFrame(renderer, target: target))
            scrolls.append(
                try await measureFrame(renderer, target: target, scrollOffset: Double(frame))
            )
        }

        let rebuild = FrameTiming.median(rebuilds)
        let scroll = FrameTiming.median(scrolls)
        #if DEBUG
            let build = "debug"
        #else
            let build = "release"
        #endif
        print(
            """
            Full-screen frame, \(width)×\(height) px, \(build) build:
              first frame:  CPU \(firstFrame.cpu), GPU \(firstFrame.gpu)
              new content:  CPU \(rebuild.cpu), GPU \(rebuild.gpu)  (median)
              scroll only:  CPU \(scroll.cpu), GPU \(scroll.gpu)  (median)
            """
        )
        #expect(rebuild.gpu < Self.frameBudget)
        #expect(scroll.gpu < Self.frameBudget)
        #expect(scroll.cpu < .milliseconds(2))
    }

    /// Encodes and runs one frame, returning the CPU time to encode it and the GPU time
    /// to draw it.
    private func measureFrame(
        _ renderer: FrameRenderer, target: any MTLTexture, scrollOffset: Double = 0
    ) async throws -> FrameTiming {
        let clock = ContinuousClock()
        var commandBuffer: (any MTLCommandBuffer)?
        let cpu = clock.measure {
            commandBuffer = renderer.encodeFrame(scrollOffset: scrollOffset, into: target)
        }
        let frame = try #require(commandBuffer)
        await withCheckedContinuation { continuation in
            frame.addCompletedHandler { _ in continuation.resume() }
            frame.commit()
        }
        return FrameTiming(cpu: cpu, gpu: .seconds(frame.gpuEndTime - frame.gpuStartTime))
    }
}

struct FrameTiming {
    let cpu: Duration
    let gpu: Duration

    static func median(_ timings: [FrameTiming]) -> FrameTiming {
        let middle = timings.count / 2
        return FrameTiming(
            cpu: timings.map(\.cpu).sorted()[middle],
            gpu: timings.map(\.gpu).sorted()[middle]
        )
    }
}
