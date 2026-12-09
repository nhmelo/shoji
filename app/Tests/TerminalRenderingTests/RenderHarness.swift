import CoreText
import Foundation
import ImageIO
import Metal
import Testing
import UniformTypeIdentifiers

@testable import TerminalRendering

/// Renders snapshots offscreen and compares them with reference images.
///
/// The shader library comes from the path in `SHOJI_SHADER_LIBRARY`, which `cargo xtask test`
/// sets after compiling the shaders. Reference images live in `References/` next to this
/// file. To record new ones, run the tests with `SHOJI_RECORD_REFERENCES=1` and review the
/// images like code. A mismatch writes the rendered image to `target/render-tests/`.
struct RenderHarness {
    let device: any MTLDevice
    let library: any MTLLibrary

    /// The font every rendering test uses: present on every Mac.
    ///
    /// Made once, with its bold and italic faces, before any test draws. Core Text asks
    /// the system font service (`fontd`) for them the first time, and many tests asking at
    /// once have left it never answering. See docs/swift/testing.md.
    // Safe to share: Core Text fonts are immutable, and Core Text documents them as usable
    // from many threads at once.
    nonisolated(unsafe) static let font: CTFont = {
        let font = CTFontCreateWithName("Menlo" as CFString, 13, nil)
        _ = TerminalFont(font, scale: 1)  // Looks up the bold and italic faces.
        return font
    }()

    init() throws {
        device = try #require(MTLCreateSystemDefaultDevice(), "this Mac has no Metal device")
        let path = try #require(
            ProcessInfo.processInfo.environment["SHOJI_SHADER_LIBRARY"],
            "SHOJI_SHADER_LIBRARY isn't set; run the tests with `cargo xtask test`"
        )
        library = try device.makeLibrary(URL: URL(fileURLWithPath: path))
    }

    func makeRenderer(scale: Double = 1, maximumAtlasSize: Int = 8192) throws -> FrameRenderer {
        try FrameRenderer(
            device: device, shaderLibrary: library, font: Self.font, scale: scale,
            maximumAtlasSize: maximumAtlasSize
        )
    }

    /// The size in pixels of `size` cells at `scale`.
    func pixelSize(of size: GridSize, scale: Double) -> (width: Int, height: Int) {
        let font = TerminalFont(Self.font, scale: scale)
        return (size.columns * font.cellWidth, size.rows * font.cellHeight)
    }

    /// Draws `snapshot` into a new texture exactly the size of its cells and reads it back.
    func render(
        _ snapshot: ScreenSnapshot, scale: Double = 1, scrollOffset: Double = 0
    ) throws -> RenderedImage {
        let renderer = try makeRenderer(scale: scale)
        renderer.show(snapshot)
        let (width, height) = pixelSize(of: snapshot.size, scale: scale)
        return try render(with: renderer, width: width, height: height, scrollOffset: scrollOffset)
    }

    /// Draws `renderer`'s content into a new `width` × `height` texture and reads it back.
    func render(
        with renderer: FrameRenderer, width: Int, height: Int, scrollOffset: Double = 0
    ) throws -> RenderedImage {
        let target = makeTarget(width: width, height: height)
        let commandBuffer = try #require(
            renderer.encodeFrame(scrollOffset: scrollOffset, into: target)
        )
        commandBuffer.commit()
        commandBuffer.waitUntilCompleted()
        return RenderedImage(texture: target)
    }

    func makeTarget(width: Int, height: Int) -> any MTLTexture {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: FrameRenderer.pixelFormat, width: width, height: height, mipmapped: false
        )
        descriptor.usage = .renderTarget
        descriptor.storageMode = .shared
        return device.makeTexture(descriptor: descriptor)!
    }

    /// Checks `image` against the reference image `name`, allowing small differences
    /// in glyph antialiasing between macOS versions.
    func expectMatchesReference(
        _ image: RenderedImage, named name: String,
        sourceLocation: SourceLocation = #_sourceLocation
    ) throws {
        let referenceURL = Self.referencesDirectory.appendingPathComponent("\(name).png")
        if ProcessInfo.processInfo.environment["SHOJI_RECORD_REFERENCES"] == "1" {
            try image.writePNG(to: referenceURL)
            return
        }
        guard let reference = RenderedImage(contentsOf: referenceURL) else {
            Issue.record(
                "no reference image \(name).png; record it with SHOJI_RECORD_REFERENCES=1",
                sourceLocation: sourceLocation
            )
            return
        }
        let mismatched = image.countMismatchedPixels(comparedWith: reference, tolerance: 24)
        // A tenth of a percent: a little antialiasing drift, but never a missing glyph.
        let allowed = image.width * image.height / 1000
        if mismatched > allowed {
            let outputURL = Self.outputDirectory.appendingPathComponent("\(name).png")
            try FileManager.default.createDirectory(
                at: Self.outputDirectory, withIntermediateDirectories: true
            )
            try image.writePNG(to: outputURL)
            let message = "\(mismatched) pixels differ from \(name).png (\(allowed) allowed)"
            Issue.record(
                "\(message); the rendering is at \(outputURL.path)",
                sourceLocation: sourceLocation
            )
        }
    }

    private static let testsDirectory = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    private static let referencesDirectory = testsDirectory.appendingPathComponent("References")
    /// `target/render-tests/` at the repository root, four levels up from this file.
    private static let outputDirectory =
        testsDirectory
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("target/render-tests")
}

/// Pixels read back from a render target: BGRA, rows from the top.
struct RenderedImage: Equatable {
    let width: Int
    let height: Int
    let pixels: [UInt8]

    init(width: Int, height: Int, pixels: [UInt8]) {
        self.width = width
        self.height = height
        self.pixels = pixels
    }

    init(texture: any MTLTexture) {
        let width = texture.width
        let height = texture.height
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        pixels.withUnsafeMutableBytes { buffer in
            texture.getBytes(
                buffer.baseAddress!, bytesPerRow: width * 4,
                from: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0
            )
        }
        self.init(width: width, height: height, pixels: pixels)
    }

    /// Loads a PNG written by ``writePNG(to:)``.
    init?(contentsOf url: URL) {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
            let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
        else { return nil }
        var pixels = [UInt8](repeating: 0, count: image.width * image.height * 4)
        let drawn = pixels.withUnsafeMutableBytes { buffer -> Bool in
            guard
                let context = CGContext(
                    data: buffer.baseAddress, width: image.width, height: image.height,
                    bitsPerComponent: 8, bytesPerRow: image.width * 4,
                    space: CGColorSpace(name: CGColorSpace.sRGB)!,
                    bitmapInfo: Self.bitmapInfo
                )
            else { return false }
            context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
            return true
        }
        guard drawn else { return nil }
        self.init(width: image.width, height: image.height, pixels: pixels)
    }

    /// The color of the pixel at (`x`, `y`), from the top left.
    func color(x: Int, y: Int) -> RGBColor {
        let index = (y * width + x) * 4
        return RGBColor(red: pixels[index + 2], green: pixels[index + 1], blue: pixels[index])
    }

    /// The rows from `top` on, as their own image.
    func rows(from top: Int, count: Int) -> [UInt8] {
        Array(pixels[(top * width * 4)..<((top + count) * width * 4)])
    }

    func countMismatchedPixels(comparedWith other: RenderedImage, tolerance: UInt8) -> Int {
        guard width == other.width, height == other.height else { return width * height }
        var mismatched = 0
        for pixel in 0..<(width * height) {
            let range = (pixel * 4)..<(pixel * 4 + 3)
            let differs = range.contains { index in
                let a = pixels[index]
                let b = other.pixels[index]
                return (a > b ? a - b : b - a) > tolerance
            }
            if differs { mismatched += 1 }
        }
        return mismatched
    }

    func writePNG(to url: URL) throws {
        let image = try pixels.withUnsafeBytes { buffer -> CGImage in
            let context = try #require(
                CGContext(
                    data: UnsafeMutableRawPointer(mutating: buffer.baseAddress), width: width,
                    height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                    space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: Self.bitmapInfo
                )
            )
            return try #require(context.makeImage())
        }
        let destination = try #require(
            CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)
        )
        CGImageDestinationAddImage(destination, image, nil)
        #expect(CGImageDestinationFinalize(destination))
    }

    /// BGRA with an ignored alpha byte: what the render target holds.
    private static let bitmapInfo =
        CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
}

/// Builds snapshots for tests, a line of text at a time.
struct SnapshotBuilder {
    static let white = RGBColor(red: 0xEE, green: 0xEE, blue: 0xEE)
    static let black = RGBColor(red: 0x1C, green: 0x1C, blue: 0x1C)

    let size: GridSize
    var background = SnapshotBuilder.black
    var cursor: Cursor?
    private var cells: [Cell]

    init(rows: Int, columns: Int) {
        size = GridSize(rows: rows, columns: columns)
        cells = Array(
            repeating: Cell(" ", foreground: Self.white, background: Self.black),
            count: rows * columns
        )
    }

    /// Writes `text` from (`row`, `column`). Characters in `wide` take two cells.
    mutating func write(
        _ text: String,
        row: Int,
        column: Int = 0,
        foreground: RGBColor = SnapshotBuilder.white,
        background: RGBColor = SnapshotBuilder.black,
        style: CellStyle = [],
        wide: Set<Character> = []
    ) {
        var column = column
        for character in text {
            let isWide = wide.contains(character)
            cells[row * size.columns + column] = Cell(
                character, foreground: foreground, background: background, style: style,
                isWide: isWide
            )
            column += 1
            if isWide {
                cells[row * size.columns + column] = Cell(
                    " ", foreground: foreground, background: background, style: style
                )
                column += 1
            }
        }
    }

    var snapshot: ScreenSnapshot {
        ScreenSnapshot(size: size, background: background, cells: cells, cursor: cursor)
    }
}
